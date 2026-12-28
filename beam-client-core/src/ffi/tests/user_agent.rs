//! What a request over the real transport calls itself: the server names the
//! session after it, and a request that says nothing is "Unknown device".

use std::io::{BufRead as _, BufReader, Write as _};

use super::client;

#[tokio::test]
async fn a_request_names_the_app_and_its_system_and_nothing_else() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
    let address = listener.local_addr().expect("bound");
    let served = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("a connection");
        let lines = BufReader::new(stream.try_clone().expect("a handle")).lines();
        let user_agent = lines
            .map(|line| line.expect("a header line"))
            .take_while(|line| !line.is_empty())
            .find_map(|line| {
                let (name, value) = line.split_once(": ")?;
                name.eq_ignore_ascii_case("user-agent")
                    .then(|| value.to_owned())
            });
        let _ = stream.write_all(b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\n\r\n");
        user_agent
    });

    let client = client();
    client
        .add_server(format!("http://{address}"), None)
        .await
        .expect("added");
    let _ = client.health().await;

    let user_agent = served.join().expect("served").expect("it says something");
    let (app, system) = user_agent.split_once(' ').expect("an app and a system");
    assert!(app.starts_with("Beam/"), "{user_agent}");
    assert_eq!(system, format!("({})", std::env::consts::OS));
}
