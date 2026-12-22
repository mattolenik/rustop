fn main() {
    if let Err(e) = signal_panel::daemon::run() {
        eprintln!("signald: {e}");
        std::process::exit(1);
    }
}
