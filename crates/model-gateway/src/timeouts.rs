use super::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::{advance, pause, resume};

async fn connected() -> Result<(TcpStream, reqwest::Response)> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/v1", listener.local_addr()?);
    let gateway = Gateway::new("openai", &url, String::new(), "example")?;
    let send = gateway.client.get(url).send();
    let serve = async {
        let (mut socket, _) = listener.accept().await?;
        let mut bytes = [0; 2048];
        assert!(socket.read(&mut bytes).await? > 0);
        socket
            .write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
            )
            .await?;
        Ok::<_, std::io::Error>(socket)
    };
    let (socket, response) = tokio::join!(serve, send);
    Ok((socket?, response?))
}

// Advance only between actual socket reads. Don't let Tokio fast-forward through network I/O.
async fn elapse(seconds: u64) {
    pause();
    advance(Duration::from_secs(seconds)).await;
    resume();
}

#[tokio::test]
async fn active_stream_survives_the_old_total_deadline() -> Result<()> {
    let (mut socket, response) = connected().await?;
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let reader = tokio::spawn(async move {
        stream::read(response, Provider::OpenAi, |event| {
            if let Update::Text(t) = event {
                tx.send(t.to_owned()).unwrap();
            }
        })
        .await
    });
    let started = tokio::time::Instant::now();
    for text in ["a", "b", "c"] {
        let event = json!({"choices":[{"delta":{"content":text}}]});
        socket
            .write_all(format!("data: {event}\n\n").as_bytes())
            .await?;
        assert_eq!(rx.recv().await.as_deref(), Some(text));
        elapse(70).await;
    }
    assert!(started.elapsed() >= Duration::from_secs(210));
    let done = json!({"choices":[{"delta":{},"finish_reason":"stop"}]});
    socket
        .write_all(format!("data: {done}\n\n").as_bytes())
        .await?;
    assert_eq!(reader.await??.text, "abc");
    Ok(())
}

#[tokio::test]
async fn idle_body_reports_a_read_stall_not_a_decoding_error() -> Result<()> {
    let (_socket, response) = connected().await?;
    pause();
    let result = stream::read(response, Provider::OpenAi, |_| {}).await;
    let error = result.err().context("idle stream did not fail")?;
    assert_eq!(error.to_string(), "模型响应中断：120 秒未收到数据");
    Ok(())
}
