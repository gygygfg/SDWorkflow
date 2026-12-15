WebView2Loader.dll
=================

用途
----
SDWorkflow 的桌面窗口用 Windows 11 自带的 WebView2 渲染界面。exe 在启动时需要
这个 160KB 的装载器（WebView2Loader.dll）去找到系统里的 WebView2 运行时；
WebView2 运行时本身是 Windows 11 的组件，不随应用打包。

来源
----
crates.io 的 `webview2-com-sys` 0.38.2 包内 `x64/WebView2Loader.dll`
（由 Microsoft Edge WebView2 SDK 提供），构建时由 `scripts/windows/build-windows.sh`
复制到安装目录。

许可 / 分发
-----------
随 Microsoft Edge WebView2 SDK 分发，允许随应用再分发。未做任何修改。
参考：https://learn.microsoft.com/microsoft-edge/webview2/
