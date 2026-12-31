use std::time::Duration;

use axum::extract::ws::{CloseFrame, Message, WebSocket};

const CLOSE_WAIT: Duration = Duration::from_secs(2);

pub async fn close(socket: &mut WebSocket, code: u16) {
    let frame = CloseFrame {
        code,
        reason: "".into(),
    };
    let handshake = async {
        if socket.send(Message::Close(Some(frame))).await.is_err() {
            return;
        }
        // Dropped with the answer unread, the connection may be reset and lose the close frame.
        while let Some(Ok(message)) = socket.recv().await {
            if matches!(message, Message::Close(_)) {
                return;
            }
        }
    };
    let _ = tokio::time::timeout(CLOSE_WAIT, handshake).await;
}
