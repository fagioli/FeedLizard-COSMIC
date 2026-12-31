// SPDX-License-Identifier: MPL-2.0
//! Exercise the real SDK against ephemeral loopback WebSockets. Only this
//! private test fixture can construct a client without a secure relay URL.
use super::*;
use futures::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio_tungstenite::{accept_async, tungstenite::Message};

#[derive(Clone, Copy)]
enum Response {
    Accept,
    Reject,
    Silent,
}

async fn local_client(responses: &[Response]) -> RelayClient {
    let mut relays = Vec::new();
    for &response in responses {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        relays.push(format!("ws://{}", listener.local_addr().unwrap()));
        tokio::spawn(async move {
            let mut saved: Option<Value> = None;
            while let Ok((socket, _)) = listener.accept().await {
                let Ok(mut ws) = accept_async(socket).await else {
                    continue;
                };
                while let Some(Ok(frame)) = ws.next().await {
                    if !frame.is_text() || matches!(response, Response::Silent) {
                        continue;
                    }
                    let msg: Value = serde_json::from_str(frame.to_text().unwrap()).unwrap();
                    let reply = match msg[0].as_str() {
                        Some("EVENT") => {
                            let ok = matches!(response, Response::Accept);
                            if ok {
                                saved = Some(msg[1].clone());
                            }
                            json!(["OK", msg[1]["id"], ok, ""])
                        }
                        Some("REQ") => {
                            if let Some(event) = &saved
                                && msg[2]["authors"][0] == event["pubkey"]
                                && msg[2]["kinds"][0] == EVENT_KIND
                                && msg[2]["#d"][0] == event["tags"][0][1]
                            {
                                let item = json!(["EVENT", msg[1], event]);
                                ws.send(Message::text(item.to_string())).await.unwrap();
                            }
                            json!(["EOSE", msg[1]])
                        }
                        _ => continue,
                    };
                    if ws.send(Message::text(reply.to_string())).await.is_err() {
                        break;
                    }
                }
            }
        });
    }
    RelayClient {
        relays,
        timeout: Duration::from_secs(2),
    }
}

#[tokio::test]
async fn five_acknowledgements_yield_one_restorable_snapshot() {
    let client = local_client(&[Response::Accept; 5]).await;
    let key = generate_key().unwrap().nsec;
    let event = create_backup_event(&key, tests::OPML, 100).unwrap();
    let receipt = client.publish(&event).await.unwrap();
    assert_eq!((receipt.successful_relays, receipt.failed_relays), (5, 0));
    let history = client.fetch_history(&key).await.unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].source_relays.len(), 5);
    assert_eq!(history[0].opml, tests::OPML);
    let other = generate_key().unwrap().nsec;
    assert!(matches!(
        client.fetch_history(&other).await,
        Err(BackupError::NotFound)
    ));
}

#[tokio::test]
async fn timeouts_preserve_receipts_and_do_not_imply_empty_history() {
    use Response::*;
    let client = local_client(&[Accept, Accept, Accept, Reject, Silent]).await;
    let key = generate_key().unwrap().nsec;
    let event = create_backup_event(&key, tests::OPML, 100).unwrap();
    let receipt = client.publish(&event).await.unwrap();
    assert_eq!((receipt.successful_relays, receipt.failed_relays), (3, 2));
    let other = generate_key().unwrap().nsec;
    let (history, missing) = tokio::join!(client.fetch_history(&key), client.fetch_history(&other));
    assert_eq!(history.unwrap()[0].source_relays.len(), 3);
    assert!(matches!(missing, Err(BackupError::IncompleteSearch)));
}

#[test]
fn production_relay_configuration_requires_tls() {
    assert!(RelayClient::new(vec!["ws://127.0.0.1:9999".into()]).is_err());
}

#[tokio::test]
async fn reading_events_roundtrip_five_relays_and_stay_out_of_backups() {
    let client = local_client(&[Response::Accept; 5]).await;
    let key = generate_key().unwrap().nsec;
    let id = feedlizard_core::identity::article_id(
        &feedlizard_core::identity::feed_id("https://example.com/feed/"),
        Some("story-1"),
        None,
        None,
        None,
    );
    let item = feedlizard_core::reading_sync::State {
        id,
        read: true,
        read_at: 99800,
        star: true,
        star_at: 99111,
        full: true,
        progress: 0.525,
        position_at: 99110,
    };
    let reference: Vec<feedlizard_core::reading_sync::State> = serde_json::from_str(include_str!(
        "../../../fixtures/compatibility/reading-v1.json"
    ))
    .unwrap();
    assert_eq!(reference, std::slice::from_ref(&item));
    let event = create_reading_event(&key, std::slice::from_ref(&item), 100).unwrap();
    let receipt = client.publish(&event).await.unwrap();
    assert_eq!(receipt.successful_relays, 5);
    let (items, partial) = client.fetch_reading(&key, 105).await.unwrap();
    assert!(!partial);
    assert_eq!(items, vec![item]);
    assert!(matches!(
        client.fetch_history(&key).await,
        Err(BackupError::NotFound)
    ));
}
