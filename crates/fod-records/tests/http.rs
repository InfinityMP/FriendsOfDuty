//! The server over HTTP, with tokens as the Identity Provider signs them.

use fod_infinity::token::test_issuer::Issuer;
use fod_records::{App, http::unix, store::Store};
use serde_json::{Value, json};

const ISSUER: &str = "https://id.test.invalid";

fn start() -> (String, Issuer) {
    let issuer = Issuer::new(ISSUER, 3);
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    let app = App::new(Store::in_memory().unwrap(), &url, ISSUER);
    app.take_keys(&issuer.keys()).unwrap();
    std::thread::spawn(move || fod_records::serve(app, l, std::future::pending()));
    (url, issuer)
}

fn get(url: &str) -> (u16, Value) {
    match ureq::get(url).call() {
        Ok(r) => (r.status(), r.into_json().unwrap()),
        Err(ureq::Error::Status(s, r)) => (s, r.into_json().unwrap_or_default()),
        Err(e) => panic!("{e}"),
    }
}

fn post(url: &str, token: &str, body: Value) -> (u16, Value) {
    match ureq::post(url).set("Authorization", &format!("Bearer {token}")).send_json(body) {
        Ok(r) => (r.status(), r.into_json().unwrap()),
        Err(ureq::Error::Status(s, r)) => (s, r.into_json().unwrap_or_default()),
        Err(e) => panic!("{e}"),
    }
}

#[test]
fn scores_need_a_token_for_this_server_and_make_the_boards() {
    let (url, issuer) = start();
    let scores = format!("{url}/v1/scores");
    let ann = issuer.sign("Ann", &url, unix());
    assert_eq!(post(&scores, &ann, json!({"board": 0, "kills": 12, "deaths": 5})), (200, json!({"rank": 1})));
    let bob = issuer.sign("Bob", &url, unix());
    assert_eq!(post(&scores, &bob, json!({"kills": 20, "deaths": 2})).1, json!({"rank": 1}));
    // A token for another server, or none, is not taken.
    let elsewhere = issuer.sign("Cid", "https://elsewhere.invalid", unix());
    assert_eq!(post(&scores, &elsewhere, json!({"kills": 1, "deaths": 1})).0, 401);
    assert_eq!(post(&scores, "", json!({"kills": 1, "deaths": 1})).0, 401);
    assert_eq!(post(&scores, &ann, json!({"board": 9, "kills": 1, "deaths": 1})).0, 404);

    let (status, board) = get(&format!("{url}/v1/boards/0?first=1&count=10"));
    assert_eq!((status, board["total"].as_u64()), (200, Some(2)));
    let names: Vec<_> = board["rows"].as_array().unwrap().iter().map(|r| r["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["Bob", "Ann"]);
    assert_eq!(board["rows"][1]["deaths"], 5);

    let (_, some) = get(&format!("{url}/v1/boards/0/players?names=ann,nobody"));
    assert_eq!((some["rows"][0]["place"].as_u64(), some["rows"][1].is_null()), (Some(2), true));

    // The Infinity Launcher's: the month, and a player's place in it.
    let (_, month) = get(&format!("{url}/v1/boards/month?limit=50"));
    assert_eq!(month["lines"][0], json!({"place": 1, "name": "Bob", "value": 20}));
    let (_, me) = get(&format!("{url}/v1/players/Ann"));
    assert_eq!((me["month_place"].as_u64(), me["month_points"].as_u64()), (Some(2), Some(12)));
    assert_eq!(get(&format!("{url}/v1/players/nobody")).0, 404);
}
