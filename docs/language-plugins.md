# 内置语言插件

Nyan-Q 0.3.x 的编辑器基于 GPUI Kit 内置代码编辑器，不启动外部 LSP 进程。
语法高亮、语法诊断、代码补全和格式化能力由 `crates/nyanq-lang/` 中的静态语言插件提供，
GUI 集成位于 `apps/nyanq-app/src/editor/`。

## 结构

```text
crates/nyanq-lang/src/
  lib.rs
    Diagnostic / DiagnosticSeverity
    CompletionItem / CompletionRequest
    FormatResult
    LanguageProvider trait
    LanguageRegistry
  yaml_provider.rs   YAML 诊断、补全、Mihomo 配置语义校验
  js_provider.rs     JavaScript 诊断、main 入口检查、补全
  formatter.rs        YAML / JavaScript 无外部进程格式化
```

`LanguageRegistry` 在 `new()` 中注册 `yaml` 与 `javascript` 两个 provider。
`provider_for_path()` 按文件扩展名选择插件，未命中时回退到 YAML。

## 接口

```rust
pub trait LanguageProvider: Send + Sync {
    fn id(&self) -> &'static str;
    fn display_name(&self) -> &'static str;
    fn file_extensions(&self) -> &'static [&'static str];
    fn line_comment_prefix(&self) -> &'static str;
    fn supports_formatting(&self) -> bool;
    fn format(&self, text: &str) -> FormatResult;
    fn diagnose(&self, text: &str) -> Vec<Diagnostic>;
    fn completions(&self, request: &CompletionRequest<'_>) -> Vec<CompletionItem>;
}
```

诊断行列均为 0-based；`FormatResult` 包含 `ok`、格式化后的 `text` 与失败原因。
插件必须可跨线程使用，编辑器和脚本工作线程共享同一套值类型。

## 编辑器集成

- 文本变化后防抖执行 `diagnose()`，在编辑器中显示波浪线和悬停诊断；
- 输入时防抖调用 `completions()`，也支持 `Ctrl+Space` 主动触发；
- `Ctrl+/` 使用插件提供的行注释前缀，跳过空行与纯空白行；
- `Shift+Alt+F` 调用 `format()`，成功后作为一个撤销步骤替换整个文档；
- 高亮由 GPUI Kit 编辑器的 tree-sitter 支持，语言插件负责语义层能力；
- 文档过大时跳过实时诊断/格式化，避免阻塞输入。

## 格式化行为

- **YAML**：基于 `saphyr-parser` 保序解析，按块结构重新缩进为 2 空格步进，
  保留注释并对齐相邻节点，折叠多余空行。块标量（`|`/`>`）内容随父级整体平移；
  格式化前后会校验语义，键、值、锚点、合并键和文档数发生变化时拒绝应用。
- **JavaScript**：只整理缩进与多余空行，不改变换行位置、运算符空格或引号风格；
  字符串、模板字符串内容、正则字面量与注释内部保持原样。
- 格式化失败时保留原文，并通过编辑器状态栏报告原因。

## 内置 YAML 插件

- 使用 `saphyr-parser` 报告语法错误、重复映射键、未定义锚点、多文档和不合法
  `tun.route-exclude-address` IP/CIDR；
- 识别引号内字符串与注释边界，避免把 URL 片段或节点名中的 `#` 误判为注释；
- 补全 Mihomo 常用顶层字段、嵌套字段、枚举值和规则类型；
- 从当前 YAML 解析代理节点名，提供 `proxy-groups` 节点补全。

## 内置 JavaScript 插件

- 通过 QuickJS 编译阶段做语法检查，不执行脚本；
- 检查 `main` 入口，支持函数声明、变量赋值、`globalThis.main` 与无括号单参箭头函数；
- 提供关键字、全局对象、`console.*`、`config.*`、`config.dns.*` 与
  `config["..."]` 补全；
- 提供 `main` / `async main` 代码片段，并将光标定位到函数体；
- 格式化与语法检查均在进程内完成，不依赖 Node.js 或外部运行时。

## 新增语言

1. 在 `crates/nyanq-lang/src/` 实现一个 `LanguageProvider`；
2. 在 `LanguageRegistry::new()` 中注册 provider；
3. 如需格式化，重写 `supports_formatting()` 与 `format()`；
4. 在 `apps/nyanq-app/src/editor/` 中确认扩展名映射和菜单入口可用。

插件为编译期静态注册，不加载外部 DLL，也不启动子进程。新增语言后至少运行：

```powershell
cargo test -p nyanq-lang --locked
cargo test --workspace --locked
```
