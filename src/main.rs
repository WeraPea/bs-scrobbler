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

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct MapData {
    game_version: String,
    in_level: bool,
    level_paused: bool,
    level_finished: bool,
    level_failed: bool,
    level_quit: bool,
    hash: Option<String>,
    level_id: Option<String>,
    song_name: String,
    song_sub_name: String,
    song_author: String,
    mapper: String,
    mappers: Vec<String>,
    bsr_key: Option<String>,
    // cover_image: Option<String>,
    duration: u32,
    // bpm: Option<u32>,
    // njs: Option<f64>,
    // practice_mode: bool,
    // practice_mode_modifiers: PracticeModeModifiers,
    unix_timestamp: u64,
}

// #[derive(Debug, Serialize, Deserialize)]
// #[serde(rename_all = "PascalCase")]
// struct PracticeModeModifiers {
//     song_speed_mul: f32,
//     start_in_advance_and_clear_notes: bool,
//     song_start_time: f32,
// }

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
) -> Result<(), Error> {
    let client = Client::new();

    let listen_data = serde_json::json!({
        "listen_type": "single",
        "payload": [
            {
                "listened_at": unix_timestamp/1000-duration as u64,
                "track_metadata": {
                    "additional_info": {
                        "media_player": "Beat Saber",
                        "media_player_version": game_version,
                        "submission_client": "bs-scrobbler",
                        "submission_client_version": "0.1",
                    },
                    "artist_name": song_author,
                    "track_name": song_name,
                    "duration": duration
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
                                if percentage >= 60_f32 || elapsed >= 30 {
                                    println!("Scrobbling");
                                    scrobble(
                                        &data.song_name,
                                        &data.song_author,
                                        data.duration,
                                        data.unix_timestamp,
                                        &api_token_clone,
                                        &data.game_version,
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
