# Nyan-Q Helper 服务

Nyan-Q 的 TUN 模式不再让整个 GUI 以管理员身份重启。首次启用 TUN 时，会请求一次 UAC
安装常驻的 Windows 服务 `NyanQHelperService`；之后 GUI 保持普通权限，通过本地
命名管道让 Helper 启动带 TUN 的 Mihomo 内核。

## 工作方式

```text
Nyan-Q.exe（普通用户权限）
    │ 命名管道 \\.\pipe\nyanq-service
    ▼
nyanq-service.exe（Windows 服务 NyanQHelperService，LocalSystem）
    │ 创建子进程
    ▼
mihomo.exe（TUN 配置）
```

- 首次启用 TUN：UAC 只用于安装/更新 Helper。
- 后续启动：服务已注册为 `AutoStart`，GUI 直接连接服务，不再请求 UAC。
- 服务只负责启动/停止内核，不重启 Nyan-Q。
- 关闭 TUN 时，GUI 停止服务中的内核并切回普通权限内核；服务本身继续常驻。

## 登录启动项与 Helper 服务

Windows 服务管理器负责启动 `NyanQHelperService`。登录启动项只用于打开 Nyan-Q 主程序。
关闭“开机自动启动”后，Helper 仍可在后台运行，后续手动打开 Nyan-Q 时可以继续使用 TUN。

安装升级、加载已保存的启动偏好或更改该偏好时，Nyan-Q 会核对当前用户的
`Run` 和 `RunOnce`。它按可执行文件路径识别本应用的重复启动命令，包括安装目录和
`%ProgramData%\Nyan-Q` 下的 Helper 与 Mihomo 副本，并移除对应的
`StartupApproved\Run` 和 `StartupApproved\Run32` 状态。其他目录中客户端使用的
同名内核会保留。卸载还会移除主程序对应的启动状态。

如果 Windows 11 的 **任务管理器 → 启动应用** 在升级后仍显示多个 Nyan-Q 子项，
请展开该组，核对每项的文件位置和命令行。反馈时附上 Windows 版本、展开后的截图和可执行文件路径，
并遮盖命令行中的密钥或订阅地址。仅凭同名子项无法判断是否存在多条登录启动命令。

## 安装位置

```text
%ProgramData%\Nyan-Q\
  nyanq-service.exe
  service.token
  service.log
  core\
    mihomo.exe
    wintun.dll
```

GUI 从安装目录读取令牌并连接：

```text
\\.\pipe\nyanq-service
```

## 安全边界

- 令牌为 256 位随机数，通过 Windows `CreateFileW` + 受限 DACL 原子创建于
  `%ProgramData%\Nyan-Q\service.token`（仅允许 `SYSTEM`、`Administrators` 与安装用户读取），
  消除写入前后的权限窗口。
- 服务不接收任意可执行文件路径，只启动安装目录中的 `core\mihomo.exe`。
- Core 从受保护目录启动，GUI 目录中的 `mihomo.exe` 被替换不会直接变成 SYSTEM 进程。
- 启动内核前会校验控制器端口（`1–65535`），拒绝 UNC 路径、系统受保护目录/盘符根目录以及
  符号链接或 NTFS 目录联接（涵盖数据目录、运行配置与 `runtime\core.log` 日志轮转），并要求
  配置文件的规范路径位于数据目录内且扩展名为 `.yaml`/`.yml`。
- 命名管道服务端对单帧请求设置了缓冲区大小与读取超时上限；`runtime\core.log` 达到 2 MB 时
  自动轮转为 `core.log.1`。
- Helper 协议版本相同时，小版本升级无需重复触发 UAC 重装；仅协议变化或服务缺失时才重新安装，
  安装/卸载过程会对文件锁和 `ERROR_SERVICE_MARKED_FOR_DELETE` 自动重试，并在停止时向 SCM
  上报 `SERVICE_STOP_PENDING`。

## 通信故障与恢复

- `ping`、`status` 请求遇到连接中断时，会新建管道重试一次，并重新读取令牌以适应
  Helper 更新。启动和停止命令不会因响应丢失而盲目重发。
- 连接、发送、读取和重试共用请求总时限，状态查询总时限为 800 ms，避免重试成倍延长等待。
- 状态查询失败后，GUI 继续自动重连，间隔逐步增加到最多 5 秒；恢复后回到每秒查询。
  首次中断、每隔 15 秒的持续失败，以及恢复成功都会记入 GUI 日志。
- 通信故障期间，GUI 会向 `127.0.0.1` 的控制器发送带认证的 `/version` 探活请求，
  并通过保留的 Windows 进程句柄核验内核。仅确认进程退出，或 Helper 明确报告停止
  且控制器也不可用时，才判定退出。无法获取进程权限属于“状态未知”，不会当作退出。
- 停止请求没有获得确认时，GUI 保留当前会话并恢复监测，提示稍后重试。
- 错误详情包含 `command`、`stage`、重试次数、`socketError`、连接状态、耗时、超时值、
  待发送/已接收字节数和系统错误文本；控制器核验包含 HTTP/网络错误及进程核验结果。
  不记录令牌、控制器密钥或完整请求/响应内容。

日志通常位于 `%LOCALAPPDATA%\Nyan-Q\nyan-q.log`；便携版位于应用目录的
`data\nyan-q.log`。排查时保留首次中断到恢复或确认退出期间的日志。

> 注意：Helper 安装程序位于当前用户的 Nyan-Q 安装目录，UAC 是这里的信任边界。
> 正式分发包应进行代码签名；不要从不可信或被替换过的安装目录批准 Helper 安装。

## 系统代理

系统代理和 TUN 可以同时开启。关闭 TUN 时，如果系统代理已开启，Nyan-Q 会保留
Windows 代理设置并切回普通权限内核。切换失败时，若无法确认内核仍在运行，
Nyan-Q 会尝试恢复接管前的代理设置。

如果只开启了 TUN，可以按以下步骤改用系统代理。

1. 在 Nyan-Q 中关闭 TUN；
2. 开启“系统代理”；
3. GUI 会把当前用户的 Windows Internet Settings 指向
   `127.0.0.1:<mixed-port>`，并通知 WinINET。

系统代理是用户级 HKCU 设置，不需要管理员权限，也不需要 Helper 服务。
不遵循 Windows 系统代理的程序仍需使用 TUN 或手动代理。

## 卸载 Helper

通过 Nyan Setup 安装包卸载 Nyan-Q 时，安装器会停止并删除
`NyanQHelperService`，并清理其服务注册。便携版或手动安装场景可以在管理员终端运行：

```powershell
& "$env:ProgramData\Nyan-Q\nyanq-service.exe" --uninstall
```

只删除 GUI 而保留 Helper 不会影响 GUI 的数据目录；如果不再使用 TUN，建议执行上面的
命令删除服务和受保护的 Core 副本。
