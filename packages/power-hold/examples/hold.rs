//! Holds this computer awake, or its screen on too, for a while: `hold <awake|screen> [seconds]`.

use std::time::Duration;

use ghostex_power_hold::{Hold, PowerHold};

fn main() {
    let mut arguments = std::env::args().skip(1);
    let hold = match arguments.next().as_deref() {
        Some("awake") => Hold::Awake,
        Some("screen") => Hold::AwakeAndScreen,
        _ => {
            eprintln!("Usage: hold <awake|screen> [seconds]");
            std::process::exit(2);
        }
    };
    let seconds = arguments.next().and_then(|text| text.parse().ok());
    let power = PowerHold::new(std::env::var("WAYLAND_DISPLAY").ok(), |problem| {
        eprintln!("{problem}")
    })
    .expect("a thread for the hold");
    power.set(hold);
    println!("holding {hold:?}");
    std::thread::sleep(Duration::from_secs(seconds.unwrap_or(60)));
    power.set(Hold::Nothing);
    std::thread::sleep(Duration::from_millis(500));
    println!("released");
}
