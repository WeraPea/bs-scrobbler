use std::env;
use std::sync::Arc;
use std::time::Duration;

use futures_util::StreamExt;
use reqwest::{Client, Error};
use serde::{Deserialize, Serialize};
use serde_json::from_str;
use tokio::sync::Mutex;
use tokio::task;
use tokio::time::sleep;
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::protocol::Message;

const MIN_LISTEN_PERCENTAGE: f32 = 60.0;
const MIN_LISTEN_SECONDS: u32 = 30;

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct MapData {
    game_version: String,
    level_paused: bool,
    level_finished: bool,
    level_failed: bool,
    level_quit: bool,
    song_name: String,
    // song_sub_name: String,
    song_author: String,
    #[serde(rename = "BSRKey")]
    bsr_key: Option<String>,
    duration: u32,
    unix_timestamp: u64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct LiveData {
    time_elapsed: u32,
}

async fn scrobble(
    song_name: &str,
    song_author: &str,
    duration: u32,
    unix_timestamp: u64,
    api_token: &str,
    game_version: &str,
    bsr_key: &Option<String>,
) -> Result<(), Error> {
    let client = Client::new();

    let mut additional_info = serde_json::json!({
        "media_player": "Beat Saber",
        "media_player_version": game_version,
        "submission_client": "bs-scrobbler",
        "submission_client_version": "0.1",
        "duration": duration,
    });

    if let Some(key) = bsr_key {
        additional_info["origin_url"] =
            serde_json::json!(format!("https://beatsaver.com/maps/{}", key));
    }

    let listen_data = serde_json::json!({
        "listen_type": "single",
        "payload": [
            {
                "listened_at": unix_timestamp/1000-duration as u64,
                "track_metadata": {
                    "additional_info": additional_info,
                    "artist_name": song_author,
                    "track_name": song_name,
                }
            }
        ]
    });

    let response = client
        .post("https://api.listenbrainz.org/1/submit-listens")
        .header("authorization", format!("Token {}", api_token))
        .json(&listen_data)
        .send()
        .await?;

    if response.status().is_success() {
        println!(
            "Successfully scrobbled the track: {} - {}",
            song_author, song_name
        );
    } else {
        eprintln!("Failed to scrobble the track: {}", response.status());
    }

    Ok(())
}

#[tokio::main]
async fn main() {
    let api_token = match env::args().nth(1) {
        Some(arg) => arg,
        None => {
            eprintln!("Error: API_TOKEN must be provided as the first argument");
            return;
        }
    };
    let url_map_data = "ws://127.0.0.1:2946/BSDataPuller/MapData";
    let url_live_data = "ws://127.0.0.1:2946/BSDataPuller/LiveData";

    let time_elapsed_arc = Arc::new(Mutex::new(0u32));

    loop {
        println!("Waiting for BSDataPuller WebSocket to become available");
        while connect_async(url_live_data).await.is_err() {
            sleep(Duration::new(5, 0)).await;
        }

        let time_elapsed = Arc::clone(&time_elapsed_arc);
        let mut live_data_task = task::spawn(async move {
            let (ws_stream, _) = match connect_async(url_live_data).await {
                Ok(w) => w,
                Err(e) => {
                    eprintln!(
                        "Failed to connect to BSDataPuller LiveData WebSocket: {}",
                        e
                    );
                    return;
                }
            };

            println!("Connected to BSDataPuller LiveData WebSocket");

            let (_, mut read) = ws_stream.split();

            while let Some(msg) = read.next().await {
                match msg {
                    Ok(Message::Text(text)) => match from_str::<LiveData>(&text) {
                        Ok(data) => {
                            let mut elapsed_guard = time_elapsed.lock().await;
                            *elapsed_guard = data.time_elapsed;
                        }
                        Err(err) => eprintln!("Failed to parse LiveData json: {}", err),
                    },
                    Ok(_) => {}
                    Err(e) => {
                        eprintln!("WebSocket error: {}", e);
                        break;
                    }
                }
            }
        });

        let time_elapsed = Arc::clone(&time_elapsed_arc);
        let api_token_clone = api_token.clone();
        let mut map_data_task = task::spawn(async move {
            let (ws_stream, _) = match connect_async(url_map_data).await {
                Ok(w) => w,
                Err(e) => {
                    eprintln!("Failed to connect to BSDataPuller MapData WebSocket: {}", e);
                    return;
                }
            };

            println!("Connected to BSDataPuller WebSocket for MapData");

            let (_, mut read) = ws_stream.split();

            while let Some(msg) = read.next().await {
                match msg {
                    Ok(Message::Text(text)) => match from_str::<MapData>(&text) {
                        Ok(data) => {
                            println!("data here:\n{:#?}", data);

                            if data.level_finished || data.level_quit || data.level_failed {
                                let elapsed = {
                                    let elapsed_guard = time_elapsed.lock().await;
                                    *elapsed_guard
                                };

                                let percentage = elapsed as f32 / data.duration as f32 * 100_f32;
                                println!(
                                "Level finished or quit/failed, time elapsed: {}s ({:.1}% of {})",
                                elapsed, percentage, data.duration
                            );
                                if percentage >= MIN_LISTEN_PERCENTAGE
                                    || elapsed >= MIN_LISTEN_SECONDS
                                {
                                    println!("Scrobbling");
                                    scrobble(
                                        &data.song_name,
                                        &data.song_author,
                                        data.duration,
                                        data.unix_timestamp,
                                        &api_token_clone,
                                        &data.game_version,
                                        &data.bsr_key,
                                    )
                                    .await
                                    .unwrap();
                                }
                            }
                        }
                        Err(err) => eprintln!("Failed to parse MapData json: {}", err),
                    },
                    Ok(_) => {}
                    Err(e) => {
                        eprintln!("WebSocket error: {}", e);
                        break;
                    }
                }
            }
        });

        tokio::select! {
            _ = &mut live_data_task => {
                eprintln!("LiveData task ended, restarting both tasks");
            }
            _ = &mut map_data_task => {
                eprintln!("MapData task ended, restarting both tasks");
            }
        }
        live_data_task.abort();
        map_data_task.abort();
    }
}
