//! Process-wide singletons for asynchronous work.
//!
//! GTK owns the main thread, so network and disk work runs on a dedicated
//! tokio runtime. The UI awaits the returned `JoinHandle`s from the GLib main
//! loop. Both objects are created lazily, exactly once (Singleton pattern).

use std::sync::OnceLock;
use std::time::Duration;

use tokio::runtime::Runtime;

pub fn runtime() -> &'static Runtime {
    static RUNTIME: OnceLock<Runtime> = OnceLock::new();
    RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(4)
            .thread_name("portablr-worker")
            .enable_all()
            .build()
            .expect("the async runtime must start")
    })
}

pub fn http() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .user_agent(concat!("Portablr/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(15))
            .build()
            .expect("the HTTP client must build")
    })
}
