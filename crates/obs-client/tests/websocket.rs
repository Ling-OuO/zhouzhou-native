use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tokio_tungstenite::{
    accept_async,
    tungstenite::{Message, Utf8Bytes},
};
use zhouzhou_obs_client::{ObsClientConfig, ObsRpc};

async fn send_json<S>(socket: &mut S, value: Value)
where
    S: futures_util::Sink<Message, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
{
    socket
        .send(Message::Text(Utf8Bytes::from(value.to_string())))
        .await
        .unwrap();
}

#[tokio::test]
async fn websocket_client_authenticates_and_decodes_v5_response() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let mut socket = accept_async(stream).await.unwrap();
        send_json(
            &mut socket,
            json!({
                "op": 0,
                "d": {
                    "obsWebSocketVersion": "5.5.0",
                    "rpcVersion": 1,
                    "authentication": {
                        "challenge": "p+3N0M1c2W9Yw2mBw==",
                        "salt": "test-salt"
                    }
                }
            }),
        )
        .await;
        let identify = socket.next().await.unwrap().unwrap();
        let Message::Text(identify) = identify else {
            panic!("expected text identify");
        };
        let identify: Value = serde_json::from_str(&identify).unwrap();
        assert_eq!(identify["op"], 1);
        assert_eq!(
            identify["d"]["authentication"],
            "fb3CVH25bWg9HSQIwotkrvXFZfL+mABJ/dnlbOgwEdQ="
        );
        send_json(
            &mut socket,
            json!({"op": 2, "d": {"negotiatedRpcVersion": 1}}),
        )
        .await;

        let request = socket.next().await.unwrap().unwrap();
        let Message::Text(request) = request else {
            panic!("expected text request");
        };
        let request: Value = serde_json::from_str(&request).unwrap();
        assert_eq!(request["op"], 6);
        assert_eq!(request["d"]["requestType"], "GetVideoSettings");
        let id = request["d"]["requestId"].as_str().unwrap();
        send_json(
            &mut socket,
            json!({
                "op": 7,
                "d": {
                    "requestType": "GetVideoSettings",
                    "requestId": id,
                    "requestStatus": {"result": true, "code": 100},
                    "responseData": {"baseWidth": 1080, "baseHeight": 1920}
                }
            }),
        )
        .await;
    });

    let config = ObsClientConfig::new(port)
        .with_password("test-password")
        .with_request_timeout(Duration::from_secs(2));
    let rpc = zhouzhou_obs_client::WebSocketObsRpc::new(config);
    let response = rpc
        .request("GetVideoSettings", json!({}), Duration::from_secs(2))
        .await
        .unwrap();
    assert_eq!(response, json!({"baseWidth": 1080, "baseHeight": 1920}));
    server.await.unwrap();
}
