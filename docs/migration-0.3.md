# Nyan-Q 0.3.x 数据迁移

0.3.x 使用新的 JSON 元数据格式，不读取 Qt 版本的 INI/旧 JSON 索引。迁移由独立程序
`nyanq-migrate.exe` 完成，而不是在主程序中保留兼容分支。

## 支持范围

仅支持 0.2.x 数据格式。标准安装路径为 `%LOCALAPPDATA%\Nyan-Q`；便携版为
`安装目录\data`；自定义数据目录可通过参数指定：

- `settings.ini` → `settings.json`
- `profiles/profiles.json` → `profiles/catalog.json`
- `scripts/scripts.json` → `scripts/catalog.json`

更早的 `%LOCALAPPDATA%\Clash-Q` 目录不会自动迁移。已有 YAML 配置、JavaScript 脚本、
脚本当前文件和历史版本会保留在原来的 `profiles/`、`scripts/` 目录中。

## 安装器行为

安装包在解压完成后执行：

```text
%INSTALL_DIR%\nyanq-migrate.exe --quiet
```

迁移程序会：

1. 解析 0.2.x 元数据；
2. 备份旧元数据到 `migration-backup\<时间戳>\`；
3. 以原子写入生成新版 JSON 索引；
4. 校验新索引可被 `SettingsStore`、`ProfileStore`、`ScriptRepository` 正常加载；
5. 成功后写入 `migration-0.3.0.complete` 标识；
6. 任一步失败则返回非零退出码，安装器中止，旧数据保留。

从 0.3.0 升级到 0.3.1 无需手动迁移。整个 0.3.x 系列沿用
`migration-0.3.0.complete` 作为完成标识。标识已存在时安装器会跳过迁移，已有新版文件也不会被覆盖。

覆盖安装会清理同目录或已失效的旧版卸载记录。这个步骤独立于数据迁移，即使已有迁移标识也会执行。
仅解压安装包（`--extract-to`）或替换便携版文件不会更新 Windows 的已安装应用列表。

## 手动迁移

从 0.2.x 便携版升级时，保留 `portable.flag` 和 `data` 目录，替换程序文件后运行以下命令。

```powershell
.\nyanq-migrate.exe --quiet
```

自定义数据目录：

```powershell
.\nyanq-migrate.exe --data-dir "D:\NyanQData" --quiet
```

迁移日志写入数据目录的 `migration.log`。

## 回滚

迁移不会删除旧元数据或旧 YAML / JavaScript 文件。若要恢复 0.2.x 数据，退出 0.3.x，
将旧元数据文件和备份目录保留，重新安装 0.2.x，再移除 0.3.x 生成的
`settings.json`、`profiles/catalog.json` 和 `scripts/catalog.json`。
