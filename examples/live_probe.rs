//! Manual check on a live Wayland session: offers a file entry, then reads
//! it back through the watcher. Run: cargo run --example live_probe
use cosmic::iced::futures::StreamExt;
use cosmic_clipboard::{clipboard, content::Clip, paste};

fn main() {
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(async {
        let mut stream = Box::pin(clipboard::clipboard_stream());
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        let clip = Clip::files(&["/etc/hostname".into(), "/tmp/zażółć gęślą.txt".into()]);
        let _done = paste::set_clipboard(&clip).expect("set clipboard");
        let types = std::process::Command::new("wl-paste").arg("--list-types").output().unwrap();
        println!("offered types:\n{}", String::from_utf8_lossy(&types.stdout));
        for t in ["x-special/gnome-copied-files", "text/uri-list", "text/plain"] {
            let o = std::process::Command::new("wl-paste").args(["-n", "-t", t]).output().unwrap();
            println!("{t}: {:?}", String::from_utf8_lossy(&o.stdout));
        }
        loop {
            let got = tokio::time::timeout(std::time::Duration::from_secs(3), stream.next()).await;
            match got {
                Ok(Some(c)) if c == clip => { println!("watcher captured: {:?} OK", c.kind); break; }
                Ok(Some(c)) => println!("watcher saw other entry: {:?}", c.kind),
                _ => { println!("watcher captured nothing"); break; }
            }
        }
    });
}
