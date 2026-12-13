//! 网页演示的 wasm 入口：界面与全部逻辑都在 `fullfold-app` 库里，这里只导出启动钩子。

#[cfg(target_family = "wasm")]
#[wasm_bindgen::prelude::wasm_bindgen(start)]
pub fn start() {
    fullfold_app::web::start();
}
