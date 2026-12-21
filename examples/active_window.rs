//! Print the focused window's app id and whether it counts as a terminal.
fn main() {
    let id = cosmic_clipboard::focus::active_app_id();
    let terminal = id.as_deref().is_some_and(cosmic_clipboard::focus::is_terminal);
    println!("{id:?} terminal={terminal}");
}
