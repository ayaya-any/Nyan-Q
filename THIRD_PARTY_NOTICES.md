# Third-party notices

Nyan-Q 自身源代码以 MIT License 发布（见 `LICENSE`）。发布包与静态编译产物还包含下列
第三方软件、Rust crate 与二进制组件，它们各自保留原始版权与许可证。

## GPUI Kit

- 用途：Rust GPU 加速桌面应用框架、组件库、内置代码编辑器（tree-sitter）与 Lucide 图标集。
- 授权：Apache-2.0（含内嵌 Lucide 图标 ISC 许可与相关子 crate 许可）。
- 来源：https://crates.io/crates/gpui-kit

## Mihomo

- 版本：v1.19.33（Windows amd64 compatible build, with_gvisor）。
- 用途：作为独立子进程运行的代理内核。
- 授权：GNU GPL v3。
- 许可证：`licenses/Mihomo-LICENSE.txt`。
- 源码：https://github.com/MetaCubeX/mihomo
- 发布页：https://github.com/MetaCubeX/mihomo/releases

Mihomo 进程通过本机 HTTP REST API 由 Nyan-Q 控制，未与 Nyan-Q 静态链接。

## QuickJS-ng（通过 `rquickjs`）

- 用途：执行 JavaScript 配置覆写脚本的嵌入式引擎。
- 授权：MIT License。
- 许可证：`licenses/QuickJS-ng-LICENSE.txt`。
- 源码：https://github.com/quickjs-ng/quickjs

QuickJS-ng 以静态库形式通过 `rquickjs` 编译链接进 Nyan-Q。脚本运行时没有 std/os 模块加载器，
也没有文件、网络、进程或环境变量接口。

## saphyr-parser 与其他 Rust 依赖

- 用途：纯 Rust 顺序保持 YAML 解析器（`saphyr-parser`）、异步运行时（`tokio`）、HTTP 客户端（`reqwest`）、
  差异计算（`similar`）、系统托盘（`tray-icon`）及 Windows API 绑定（`windows-sys`）。
- 授权：MIT / Apache-2.0 双许可（详见 `Cargo.lock` 中各 crate 清单）。

## Nyan Setup

- 版本：v0.1.5（提交 `604939cdee381d873e7d25ee88c72c4e6385aa50`）。由 `scripts/fetch-deps.ps1` 校验源码并应用 `scripts/installer/` 中的安装、卸载及解包校验补丁，随后由 `scripts/package.ps1` 编译。
- 用途：构建 Windows 安装包的自解压安装器生成器。
- 授权：MIT License。
- 许可证：`licenses/Nyan-Setup-LICENSE.txt`。
- 源码：https://github.com/ayaya-any/Nyan-setup

Nyan Setup 本身不随应用运行；其生成的安装器 Stub 使用静态 CRT，包含在
安装包中，不需要额外运行库。

## Microsoft Visual C++ Runtime

- 用途：应用所需的 MSVC x64 运行库。
- 授权：Microsoft Visual C++ Redistributable 许可。
- 说明：安装包内置官方 `vc_redist.x64.exe`（14.44.35211.0），在运行库缺失或版本过旧时检测并安装；
  下载地址与 SHA-256 校验和见 `scripts/fetch-deps.ps1`。
- 参考：https://learn.microsoft.com/cpp/windows/latest-supported-vc-redist

## Wintun

- 版本：0.14.1（amd64 预编译 `wintun.dll`）。
- 用途：供 Mihomo 的 Windows TUN 模式创建虚拟网卡。
- 版权：WireGuard LLC。
- 许可证：`licenses/Wintun-LICENSE.txt`（预编译二进制许可）。
- 项目主页：https://www.wintun.net/

## 说明

`tools/` 和 `third_party/` 不随源码提交。打包脚本按
`scripts/fetch-deps.ps1` 中的固定版本从官方来源下载 Mihomo 和 Wintun（及安装包模式下的
Nyan Setup 源码与 `vc_redist.x64.exe`），并按 SHA-256 校验。

本文件不构成法律意见。分发二进制包前，请根据实际分发方式重新审阅所有
许可证的要求，并确保相应的源代码获取方式与许可证文本随包提供。
