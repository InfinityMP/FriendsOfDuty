//! Writes an account file for an Identity Provider on this computer, as the Infinity Launcher would, so that a copy of
//! the game can be tried with a made-up account. Never for the real one: its accounts are made in the Launcher.
//!
//! cargo run -p fod-infinity --features issuer --example test_account -- <folder> <identity> <name> <pin>
//! and then INFINITY_ACCOUNTS_DIR=<folder> INFINITY_IDENTITY=<identity> for the game.

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let [dir, identity, name, pin] = a.as_slice() else {
        eprintln!("usage: test_account <folder> <identity> <name> <pin>");
        std::process::exit(2);
    };
    let identity = fod_infinity::canonical(identity);
    if identity == fod_infinity::IDENTITY {
        eprintln!("test_account: not for Infinity's own Identity Provider");
        std::process::exit(1);
    }
    fod_infinity::account::write_test_store(std::path::Path::new(dir), &identity, name, pin);
    println!("{name} is signed in to {identity} in {dir}");
}
