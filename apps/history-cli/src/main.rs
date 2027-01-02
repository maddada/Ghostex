fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    ghostex_history::run(&args, &|_| true, &|_| true)
}
