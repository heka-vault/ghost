//! `GhostClient` over the Unix socket against the real control server.

use std::time::Duration;

use ghost_api::{ClientError, GhostClient, Phase};

use crate::common::World;

#[tokio::test]
async fn the_cli_reaches_the_daemon_over_the_socket() {
    let w = World::new();
    w.state.set_phase(Phase::Passive);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("api.sock");
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let router = ghost_api::router(w.deps());
    let served = {
        let path = path.clone();
        tokio::spawn(async move {
            ghost_api::serve(&path, router, async {
                let _ = stopped.await;
            })
            .await
        })
    };
    for _ in 0..50 {
        if path.exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let client = GhostClient::new(&path);
    let status = client.status().await.unwrap();
    assert_eq!(status["phase"], "passive");
    assert_eq!(status["version"], "test");

    let list = client.set_listening(false, Some(10)).await.unwrap();
    assert_eq!(list["listening"], false);

    // A password goes in through the client; nothing reads it back.
    let reply = client
        .set_password("OPENROUTER_API_KEY", "sk-or-test-value-0123456789")
        .await
        .unwrap();
    assert_eq!(reply.status, 200);
    assert!(
        !reply
            .body
            .to_string()
            .contains("sk-or-test-value-0123456789")
    );
    assert_eq!(
        client
            .delete_password("OPENROUTER_API_KEY")
            .await
            .unwrap()
            .status,
        200
    );

    let _ = stop.send(());
    served.await.unwrap().unwrap();
    assert!(!path.exists());
    assert!(matches!(
        client.status().await.unwrap_err(),
        ClientError::Unreachable(_) | ClientError::Http(_)
    ));
}
