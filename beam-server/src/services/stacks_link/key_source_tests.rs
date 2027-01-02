//! Over a loopback listener, because what is tested is the HTTP.

use stacks_link::SecretKey;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use super::*;

/// The address of a server that answers one request with `response`, and the
/// request it got.
async fn answering(response: Vec<u8>) -> (PeerAddress, tokio::task::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let served = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = Vec::new();
        while !request.ends_with(b"\r\n\r\n") {
            request.push(socket.read_u8().await.unwrap());
        }
        // The client may hang up before the end of an answer it refuses.
        let _ = socket.write_all(&response).await;
        String::from_utf8(request).unwrap()
    });
    (PeerAddress::allowing_http(&address).unwrap(), served)
}

fn response(status: &str, headers: &str, body: &str) -> Vec<u8> {
    format!(
        "HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n{headers}\r\n{body}",
        body.len()
    )
    .into_bytes()
}

async fn fetched(response: Vec<u8>) -> Answer {
    let (address, _served) = answering(response).await;
    HttpStacksKeySource::new().unwrap().fetch(&address).await
}

#[tokio::test]
async fn the_key_and_the_clock_are_read_from_the_protocols_path() {
    let document = SecretKey::generate().unwrap().0.public_key().document();
    let (address, served) = answering(response(
        "200 OK",
        "date: Fri, 01 Jan 2027 00:00:42 GMT\r\n",
        &serde_json::to_string(&document).unwrap(),
    ))
    .await;
    let answer = HttpStacksKeySource::new().unwrap().fetch(&address).await;
    assert_eq!(answer.key.unwrap(), document);
    assert_eq!(
        answer.date.unwrap().to_rfc3339(),
        "2027-01-01T00:00:42+00:00"
    );
    let request = served.await.unwrap();
    assert!(request.starts_with("GET /api/v1/peer/key "), "{request}");
}

#[tokio::test]
async fn an_answer_without_a_key_says_what_came_instead() {
    let too_long = " ".repeat(MAX_RESPONSE_LEN + 1);
    let cases = [
        (
            response("404 Not Found", "", "{}"),
            CheckError::Status(StatusCode::NOT_FOUND),
        ),
        // Followed, this would ask whoever the answer names.
        (
            response("302 Found", "location: http://127.0.0.1:1/\r\n", ""),
            CheckError::Status(StatusCode::FOUND),
        ),
        (response("200 OK", "", "<html>"), CheckError::NotAKey),
        (response("200 OK", "", &too_long), CheckError::NotAKey),
    ];
    for (answer, expected) in cases {
        assert_eq!(fetched(answer).await.key.unwrap_err(), expected);
    }
}

/// The clock is read from a refusal too: it is why signed requests fail.
#[tokio::test]
async fn a_failed_answer_still_tells_the_time() {
    let date = "date: Fri, 01 Jan 2027 00:00:42 GMT\r\n";
    let answer = fetched(response("500 Internal Server Error", date, "")).await;
    assert!(answer.key.is_err());
    assert!(answer.date.is_some());
}

#[tokio::test]
async fn a_server_that_is_not_there_is_unreachable() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);
    let address = PeerAddress::allowing_http(&address).unwrap();
    let answer = HttpStacksKeySource::new().unwrap().fetch(&address).await;
    let error = answer.key.unwrap_err();
    assert!(matches!(error, CheckError::Unreachable(_)), "{error:?}");
    assert!(!error.to_string().contains("http://"), "{error}");
}
