use super::*;

/// A complete set, the secret in it, and this server's own fingerprint.
fn complete() -> (StacksConfig, String, Fingerprint) {
    let (own, secret) = SecretKey::generate().unwrap();
    let (stacks, _) = SecretKey::generate().unwrap();
    let config = StacksConfig {
        link_key: Some(secret.expose().to_owned()),
        url: Some("https://stacks.example.com".to_owned()),
        server_url: None,
        fingerprint: Some(stacks.fingerprint().to_string()),
        allow_http: false,
    };
    (config, secret.expose().to_owned(), own.fingerprint())
}

/// What startup says about `config`, which it refuses.
fn refusal(config: &StacksConfig) -> String {
    config
        .settings()
        .expect_err("the set is refused")
        .to_string()
}

#[test]
fn nothing_set_or_set_to_nothing_is_no_link() {
    let blank = Some("  ".to_owned());
    for config in [
        StacksConfig::default(),
        StacksConfig {
            link_key: blank.clone(),
            url: blank.clone(),
            server_url: blank.clone(),
            fingerprint: blank,
            allow_http: false,
        },
    ] {
        assert!(config.settings().unwrap().is_none());
    }
}

#[test]
fn a_complete_set_is_a_link_called_at_the_users_address_unless_another_is_given() {
    let (mut config, _, own) = complete();
    let link = config.settings().unwrap().unwrap();
    assert_eq!(link.key.fingerprint(), own);
    assert_eq!(Some(link.fingerprint.to_string()), config.fingerprint);
    assert_eq!(link.server_address, link.address);

    config.server_url = Some(" https://10.0.0.2:3000 ".to_owned());
    let link = config.settings().unwrap().unwrap();
    assert_eq!(
        link.server_address.as_url().as_str(),
        "https://10.0.0.2:3000/"
    );
    assert_eq!(
        link.address.as_url().as_str(),
        "https://stacks.example.com/"
    );
}

/// Each variable, alone absent or alone present, names exactly what is missing.
#[test]
fn an_incomplete_set_names_every_variable_that_is_missing() {
    let required = [LINK_KEY, URL, FINGERPRINT];
    let (whole, _, _) = complete();
    let only = |present: [bool; 3]| StacksConfig {
        link_key: whole.link_key.clone().filter(|_| present[0]),
        url: whole.url.clone().filter(|_| present[1]),
        fingerprint: whole.fingerprint.clone().filter(|_| present[2]),
        ..Default::default()
    };
    for present in (1..7).map(|bits| [0, 1, 2].map(|bit| bits & (1 << bit) != 0)) {
        let said = refusal(&only(present));
        for (name, present) in required.into_iter().zip(present) {
            assert_eq!(!said.contains(name), present, "{name}: {said}");
        }
    }
    for config in [
        StacksConfig {
            server_url: Some("https://10.0.0.2".to_owned()),
            ..Default::default()
        },
        StacksConfig {
            allow_http: true,
            ..Default::default()
        },
    ] {
        let said = refusal(&config);
        assert!(required.iter().all(|name| said.contains(name)), "{said}");
    }
}

#[test]
fn an_invalid_value_is_refused_by_name_and_the_secret_is_not_repeated() {
    let (whole, secret, own) = complete();
    let damaged = secret[..secret.len() - 4].to_owned();
    let cases = [
        (
            LINK_KEY,
            StacksConfig {
                link_key: Some(damaged.clone()),
                ..whole.clone()
            },
        ),
        (
            URL,
            StacksConfig {
                url: Some("https://stacks.example.com/library".to_owned()),
                ..whole.clone()
            },
        ),
        (
            SERVER_URL,
            StacksConfig {
                server_url: Some("stacks".to_owned()),
                ..whole.clone()
            },
        ),
        (
            FINGERPRINT,
            StacksConfig {
                fingerprint: Some("sha256:1234".to_owned()),
                ..whole.clone()
            },
        ),
        (
            FINGERPRINT,
            StacksConfig {
                fingerprint: Some(own.to_string()),
                ..whole
            },
        ),
    ];
    for (name, config) in cases {
        let said = refusal(&config);
        assert!(said.contains(name), "{name}: {said}");
        assert!(!said.contains(&damaged), "the secret is in: {said}");
    }
}

#[test]
fn plain_http_needs_the_setting_that_allows_it() {
    let (whole, _, _) = complete();
    let http = Some("http://stacks.internal:3000".to_owned());
    for (name, mut config) in [
        (
            URL,
            StacksConfig {
                url: http.clone(),
                ..whole.clone()
            },
        ),
        (
            SERVER_URL,
            StacksConfig {
                server_url: http,
                ..whole
            },
        ),
    ] {
        let said = refusal(&config);
        assert!(said.contains(name) && said.contains(ALLOW_HTTP), "{said}");
        config.allow_http = true;
        let link = config.settings().unwrap().unwrap();
        assert_eq!(link.server_address.as_url().scheme(), "http");
    }
}

#[test]
fn the_secret_is_not_in_the_debug_output() {
    let (config, secret, _) = complete();
    let shown = format!("{config:?} {:?}", config.settings().unwrap());
    assert!(!shown.contains(&secret), "{shown}");
    assert!(shown.contains("stacks.example.com"), "{shown}");
}
