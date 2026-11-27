$ErrorActionPreference = "Stop"

if ([Environment]::OSVersion.Platform -ne [PlatformID]::Win32NT) {
    throw "O instalador interno do AutoOS precisa ser compilado no Windows."
}

if ([string]::IsNullOrWhiteSpace($env:SMTP_BMITAG)) {
    throw "SMTP_BMITAG não está disponível no ambiente de build."
}

if ($env:AUTOOS_SLACK_BOT_TOKEN -notmatch '^\s*xoxb-\S+\s*$') {
    throw "AUTOOS_SLACK_BOT_TOKEN precisa ser um token de bot do Slack."
}

Push-Location (Join-Path $PSScriptRoot "..")
try {
    npm run tauri -- build --config src-tauri/tauri.internal.conf.json
    if ($LASTEXITCODE -ne 0) {
        throw "O build do instalador interno falhou."
    }
} finally {
    Pop-Location
}
