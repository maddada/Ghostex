//! What carries one Native chat, a sixth of gxserver's size (server/src/acp/small_program.rs).
//! Installs hold it as `bin/chat-host/ghostex`.

fn main() {
    std::process::exit(gxserver::run_small_chat_host());
}
