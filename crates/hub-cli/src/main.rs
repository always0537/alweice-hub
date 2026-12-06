fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(hub_cli::main_with(&args));
}
