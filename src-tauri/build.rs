fn main() {
    // Tauri 2：生成权限清单与上下文。缺少它时 `tauri::generate_context!` 会编译失败。
    tauri_build::build()
}
