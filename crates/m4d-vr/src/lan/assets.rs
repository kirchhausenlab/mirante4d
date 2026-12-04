pub struct StaticAsset {
    pub content_type: &'static str,
    pub body: &'static [u8],
}

pub fn lookup_receiver_asset(path: &str) -> Option<StaticAsset> {
    let clean = path.split('?').next().unwrap_or(path);
    match clean {
        "/" | "/index.html" => Some(StaticAsset {
            content_type: "text/html; charset=utf-8",
            body: include_bytes!("../../receiver/index.html"),
        }),
        "/app.js" => Some(StaticAsset {
            content_type: "text/javascript; charset=utf-8",
            body: include_bytes!("../../receiver/app.js"),
        }),
        "/gl.js" => Some(StaticAsset {
            content_type: "text/javascript; charset=utf-8",
            body: include_bytes!("../../receiver/gl.js"),
        }),
        "/decode.js" => Some(StaticAsset {
            content_type: "text/javascript; charset=utf-8",
            body: include_bytes!("../../receiver/decode.js"),
        }),
        "/zstd-worker.js" => Some(StaticAsset {
            content_type: "text/javascript; charset=utf-8",
            body: include_bytes!("../../receiver/zstd-worker.js"),
        }),
        "/zstd.wasm" => Some(StaticAsset {
            content_type: "application/wasm",
            body: include_bytes!("../../receiver/zstd.wasm"),
        }),
        "/controllers.bin" => Some(StaticAsset {
            content_type: "application/octet-stream",
            body: include_bytes!("../../receiver/controllers.bin"),
        }),
        _ => None,
    }
}
