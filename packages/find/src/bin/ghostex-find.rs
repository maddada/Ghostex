/// Times as Settings > General > Time format says (CDXC:TimeFormat 2026-12-31 in
/// packages/i18n/src/clock.rs).
fn use_time_format() {
    let path = ghostex_paths::GhostexPaths::resolve()
        .config_dir
        .join("native-sidebar-settings.json");
    let settings = ghostex_paths::settings_file::read(&path)
        .ok()
        .and_then(|read| read.object);
    ghostex_i18n::clock::set_from_settings(settings.as_ref());
}

fn main() {
    use_time_format();
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(ghostex_find::cli::run(&args));
}
