//! Product identity and third-party attribution shown on the About page.

pub const APP_NAME: &str = "NearMount";
pub const TAGLINE: &str = "Cihazlar arası sürücü erişimi.";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const DESCRIPTION: &str =
    "Bağlı cihazın depolamasını bu cihazda sürücü olarak kullanın.";

pub const REPOSITORY_URL: &str = "https://github.com/NearMount/nearmount-windows";
pub const ANDROID_DOWNLOAD_URL: &str = "https://github.com/NearMount/nearmount-android/releases/latest";

/// GitHub repository that publishes NearMount releases. Override the API
/// URL with `NEARMOUNT_UPDATE_API_URL` for local update testing.
pub const UPDATE_REPOSITORY: &str = "NearMount/nearmount-windows";

pub struct ThirdParty {
    pub name: &'static str,
    pub license: &'static str,
    pub url: &'static str,
}

pub const LIBRARIES: &[ThirdParty] = &[
    ThirdParty {
        name: "windows-rs",
        license: "MIT OR Apache-2.0",
        url: "https://github.com/microsoft/windows-rs",
    },
    ThirdParty {
        name: "Dokan",
        license: "LGPL-3.0",
        url: "https://github.com/dokan-dev/dokany",
    },
    ThirdParty {
        name: "Tokio",
        license: "MIT",
        url: "https://github.com/tokio-rs/tokio",
    },
    ThirdParty {
        name: "Quinn",
        license: "MIT OR Apache-2.0",
        url: "https://github.com/quinn-rs/quinn",
    },
    ThirdParty {
        name: "rustls",
        license: "Apache-2.0 OR ISC OR MIT",
        url: "https://github.com/rustls/rustls",
    },
    ThirdParty {
        name: "Taffy",
        license: "MIT",
        url: "https://github.com/DioxusLabs/taffy",
    },
    ThirdParty {
        name: "if-addrs",
        license: "MIT OR BSD-3-Clause",
        url: "https://github.com/messense/if-addrs",
    },
    ThirdParty {
        name: "ed25519-dalek",
        license: "BSD-3-Clause",
        url: "https://github.com/dalek-cryptography/curve25519-dalek/tree/main/ed25519-dalek",
    },
    ThirdParty {
        name: "AES-GCM",
        license: "Apache-2.0 OR MIT",
        url: "https://github.com/RustCrypto/AEADs",
    },
];
