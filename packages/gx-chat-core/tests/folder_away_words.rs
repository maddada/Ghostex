//! The card of a message whose chat could not wake because its folder is away names that folder.
use ghostex_gx_chat_core::composer::delivery_words::not_sent_words;

#[test]
fn the_card_names_the_folder() {
    for (reason, sentence) in [
        (
            "The session cannot be woken: its folder /mnt/my disk/site can't be reached because its drive isn't connected.",
            "This chat's folder is on a drive that isn't connected: /mnt/my disk/site. Connect it and your message goes out by itself, or press Retry.",
        ),
        (
            "The session is asleep and cannot be woken (its folder /mnt/a can't be reached), so nothing was sent.",
            "This chat's folder can't be reached: /mnt/a. Your message goes out by itself once it's back, or press Retry.",
        ),
        // An older gxserver, on another computer.
        (
            "The session cannot be woken: its folder /mnt/a no longer exists.",
            "This chat's folder can't be reached: /mnt/a. Put it back, then try again.",
        ),
    ] {
        assert_eq!(not_sent_words(reason).sentence, sentence);
    }
}
