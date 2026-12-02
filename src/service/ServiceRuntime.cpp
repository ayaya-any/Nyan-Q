#include "service/ServiceRuntime.h"

#include "service/ServiceProtocol.h"

#include <QDir>
#include <QFile>
#include <QFileInfo>
#include <QJsonArray>

#ifdef Q_OS_WIN
#include <windows.h>
#include <psapi.h>
#endif

namespace nq::service {
namespace {

bool isUncPath(const QString& path)
{
    return path.startsWith(QStringLiteral("\\\\")) || path.startsWith(QStringLiteral("//"));
}

bool isReparsePoint(const QString& path)
{
#ifdef Q_OS_WIN
    const std::wstring wpath = QDir::toNativeSeparators(path).toStdWString();
    const DWORD attrs = GetFileAttributesW(wpath.c_str());
    return attrs != INVALID_FILE_ATTRIBUTES && (attrs & FILE_ATTRIBUTE_REPARSE_POINT) != 0;
#else
    return QFileInfo(path).isSymLink();
#endif
}

bool isForbiddenSystemRoot(const QString& canonicalPath)
{
    const QString cleaned = QDir::cleanPath(canonicalPath);
    if (cleaned.isEmpty() || QDir(cleaned).isRoot())
        return true;
#ifdef Q_OS_WIN
    const QStringList envVars = {QStringLiteral("SystemRoot"), QStringLiteral("WINDIR"),
                                 QStringLiteral("ProgramFiles"),
                                 QStringLiteral("ProgramFiles(x86)")};
    for (const QString& var : envVars) {
        const QString value = qEnvironmentVariable(var.toUtf8().constData());
        if (value.isEmpty())
            continue;
        const QString root = QFileInfo(value).canonicalFilePath();
        if (root.isEmpty())
            continue;
        if (cleaned.compare(root, Qt::CaseInsensitive) == 0 ||
            cleaned.startsWith(root + QLatin1Char('/'), Qt::CaseInsensitive)) {
            return true;
        }
    }
#endif
    return false;
}

bool pathContainsReparseUpTo(const QString& targetPath, const QString& stopRoot)
{
    QString current = QDir::cleanPath(QFileInfo(targetPath).absoluteFilePath());
    const QString stop = QDir::cleanPath(QFileInfo(stopRoot).absoluteFilePath());
    for (int depth = 0; depth < 32 && !current.isEmpty(); ++depth) {
        if (isReparsePoint(current))
            return true;
        if (current.compare(stop, Qt::CaseInsensitive) == 0)
            break;
        const QString parent = QFileInfo(current).absolutePath();
        if (parent == current)
            break;
        current = parent;
    }
    return false;
}

}  // namespace

ServiceRuntime::ServiceRuntime(QObject* parent)
    : QObject(parent)
{
    connect(&m_process, &MihomoProcess::started, this, [this] {
        m_started = true;
        m_error.clear();
    });
    connect(&m_process, &MihomoProcess::failed, this, [this](const QString& message) {
        m_error = message;
        appendLog(message);
    });
    connect(&m_process, &MihomoProcess::finished, this, [this](int exitCode, bool crashed) {
        m_started = false;
        if (crashed || exitCode != 0)
            m_error = QStringLiteral("Mihomo 已退出（代码 %1）").arg(exitCode);
    });
    connect(&m_process, &MihomoProcess::logLine, this, &ServiceRuntime::appendLog);
}

bool ServiceRuntime::start(const QString& configPath, const QString& dataDir, int controllerPort,
                           const QString& secret, QString* error)
{
    if (configPath.isEmpty() || dataDir.isEmpty()) {
        if (error)
            *error = QStringLiteral("缺少配置或数据目录");
        return false;
    }
    if (controllerPort < 1 || controllerPort > 65535) {
        if (error)
            *error = QStringLiteral("控制器端口无效：%1").arg(controllerPort);
        return false;
    }
    if (isUncPath(configPath) || isUncPath(dataDir)) {
        if (error)
            *error = QStringLiteral("不支持网络路径作为数据目录或运行配置");
        return false;
    }

    const QFileInfo dataInfo(dataDir);
    const QFileInfo configInfo(configPath);
    if (!dataInfo.exists() || !dataInfo.isDir()) {
        if (error)
            *error = QStringLiteral("找不到数据目录：%1").arg(dataDir);
        return false;
    }
    if (!configInfo.exists() || !configInfo.isFile()) {
        if (error)
            *error = QStringLiteral("找不到运行配置：%1").arg(configPath);
        return false;
    }
    if (isReparsePoint(dataDir) || pathContainsReparseUpTo(configPath, dataDir)) {
        if (error)
            *error = QStringLiteral("拒绝使用符号链接或目录联接路径");
        return false;
    }

    const QString dataRoot = dataInfo.canonicalFilePath();
    const QString canonicalConfig = configInfo.canonicalFilePath();
    if (dataRoot.isEmpty() || canonicalConfig.isEmpty() || isForbiddenSystemRoot(dataRoot)) {
        if (error)
            *error = QStringLiteral("数据目录路径无效或受系统保护");
        return false;
    }
    const QString suffix = configInfo.suffix().toLower();
    if (suffix != QStringLiteral("yaml") && suffix != QStringLiteral("yml")) {
        if (error)
            *error = QStringLiteral("运行配置必须是 YAML 文件");
        return false;
    }

    const QString configRoot = QFileInfo(canonicalConfig).canonicalPath();
    if (!configRoot.startsWith(dataRoot + QLatin1Char('/'), Qt::CaseInsensitive) &&
        configRoot.compare(dataRoot, Qt::CaseInsensitive) != 0) {
        if (error)
            *error = QStringLiteral("运行配置必须位于 Nyan-Q 数据目录内");
        return false;
    }

    const QString runtimeDir = QDir(dataRoot).filePath(QStringLiteral("runtime"));
    const QString logPath = QDir(runtimeDir).filePath(QStringLiteral("core.log"));
    const QString rotatedLogPath = logPath + QStringLiteral(".1");
    if (isReparsePoint(runtimeDir) || isReparsePoint(logPath) || isReparsePoint(rotatedLogPath)) {
        if (error)
            *error = QStringLiteral("运行日志路径包含不安全的符号链接或目录联接");
        return false;
    }
    if (!QFile::exists(corePath())) {
        if (error)
            *error = QStringLiteral("安装目录中缺少 Mihomo 核心");
        return false;
    }

    if (m_process.isRunning() && !m_process.stopAndWait(4000)) {
        if (error)
            *error = QStringLiteral("旧的 Mihomo 核心未能及时退出，请稍后重试");
        return false;
    }

    m_logs.clear();
    m_logBase = 0;
    m_logNext = 0;
    m_error.clear();
    closeLogFile();
    m_logPath = logPath;
    QDir().mkpath(runtimeDir);
    if (!isReparsePoint(runtimeDir) && !isReparsePoint(m_logPath) &&
        !isReparsePoint(rotatedLogPath)) {
        QFile::remove(m_logPath);
        QFile::remove(rotatedLogPath);
    }

    m_process.setProgram(corePath());
    m_process.setDataDirectory(dataRoot);
    m_process.start(canonicalConfig, controllerPort, secret);
    if (!m_error.isEmpty() || !m_process.isRunning()) {
        if (error)
            *error = m_error.isEmpty() ? QStringLiteral("无法启动 Mihomo 核心") : m_error;
        return false;
    }
    return true;
}

bool ServiceRuntime::stop(QString* error)
{
    const bool stopped = m_process.stopAndWait(5000);
    if (!stopped && error)
        *error = QStringLiteral("Mihomo 核心未能及时退出");
    m_started = false;
    closeLogFile();
    return stopped;
}

QJsonObject ServiceRuntime::status(quint64 since) const
{
    QJsonObject result;
    result.insert(QStringLiteral("running"), m_process.isRunning());
    result.insert(QStringLiteral("pid"), static_cast<double>(m_process.processId()));
    result.insert(QStringLiteral("error"), m_error);

    qint64 workingSet = 0;
    bool memoryValid = false;
#ifdef Q_OS_WIN
    const qint64 pid = m_process.processId();
    if (pid > 0) {
        HANDLE process = OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, FALSE,
                                     static_cast<DWORD>(pid));
        if (process) {
            PROCESS_MEMORY_COUNTERS_EX counters = {};
            if (GetProcessMemoryInfo(process,
                                     reinterpret_cast<PROCESS_MEMORY_COUNTERS*>(&counters),
                                     sizeof(counters))) {
                workingSet = static_cast<qint64>(counters.WorkingSetSize);
                memoryValid = true;
            }
            CloseHandle(process);
        }
    }
#endif
    result.insert(QStringLiteral("memory"), static_cast<double>(workingSet));
    result.insert(QStringLiteral("memoryValid"), memoryValid);

    const quint64 begin = since < m_logBase ? 0 : since - m_logBase;
    QJsonArray logs;
    for (quint64 i = begin; i < static_cast<quint64>(m_logs.size()); ++i)
        logs.append(m_logs.at(static_cast<int>(i)));
    result.insert(QStringLiteral("logs"), logs);
    result.insert(QStringLiteral("next"), static_cast<double>(m_logBase + m_logs.size()));
    return result;
}

void ServiceRuntime::appendLog(const QString& line)
{
    if (line.isEmpty())
        return;
    m_logs.append(line);
    if (m_logs.size() > 500) {
        const int remove = m_logs.size() - 500;
        m_logs.remove(0, remove);
        m_logBase += static_cast<quint64>(remove);
    }
    ++m_logNext;
    appendLogFile(line);
}

void ServiceRuntime::closeLogFile()
{
    if (m_logFile.isOpen()) {
        m_logFile.flush();
        m_logFile.close();
    }
    m_logFileBytes = 0;
}

void ServiceRuntime::appendLogFile(const QString& line)
{
    if (m_logPath.isEmpty())
        return;
    const QString rotatedPath = m_logPath + QStringLiteral(".1");
    const QString runtimeDir = QFileInfo(m_logPath).absolutePath();
    if (isReparsePoint(runtimeDir) || isReparsePoint(m_logPath) || isReparsePoint(rotatedPath)) {
        closeLogFile();
        return;
    }
    constexpr qint64 kMaxCoreLogBytes = 2 * 1024 * 1024;
    if (m_logFile.isOpen() && m_logFileBytes >= kMaxCoreLogBytes) {
        closeLogFile();
        QFile::remove(rotatedPath);
        QFile::rename(m_logPath, rotatedPath);
    }
    if (!m_logFile.isOpen()) {
        m_logFile.setFileName(m_logPath);
        if (!m_logFile.open(QIODevice::WriteOnly | QIODevice::Append | QIODevice::Text))
            return;
        m_logFileBytes = m_logFile.size();
    }
    const QByteArray bytes = line.toUtf8() + '\n';
    const qint64 written = m_logFile.write(bytes);
    if (written > 0)
        m_logFileBytes += written;
    m_logFile.flush();
}

}  // namespace nq::service
