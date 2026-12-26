# Full-stack orchestration: compose up -> seed -> simulator --serve -> python test.
# Exit code propagates the python test result.
# NOTE: Continue, not Stop — PowerShell 5.1 turns native stderr (docker build progress) into terminating errors.
$ErrorActionPreference = 'Continue'
$root = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
$compose = @('-f', "$root\infra\docker-compose.yml", '--env-file', "$root\infra\.env")

docker compose @compose up -d --build backend 2>&1 | Select-Object -Last 3
$deadline = (Get-Date).AddSeconds(120)
$healthy = $false
while ((Get-Date) -lt $deadline) {
  try {
    $r = Invoke-RestMethod -Uri 'http://127.0.0.1:8080/health' -TimeoutSec 3
    if ($r.status -eq 'ok') { $healthy = $true; break }
  } catch { Start-Sleep -Seconds 2 }
}
if (-not $healthy) { Write-Error 'backend not healthy'; docker compose @compose logs backend --tail 40; exit 1 }
Write-Host 'backend healthy'

$db = (docker compose @compose ps -q db).Trim()
Get-Content "$root\infra\scripts\seed.sql" -Raw | docker exec -i $db psql -U smart -d smart_home -v ON_ERROR_STOP=1 2>&1 | Select-Object -Last 3

$env:MQTT_HOST = '127.0.0.1'
$env:MQTT_PORT = '18883'
$env:MQTT_USE_TLS = '1'
$env:MQTT_CA = "$root\infra\certs\ca.crt"
$simPath = "$root\tools\simulator\simulator.py"
$sim = Start-Process python -ArgumentList "`"$simPath`"", '--serve' -PassThru -NoNewWindow
Start-Sleep -Seconds 3
try {
  $env:DB_CONTAINER = $db
  $env:API_BASE = 'http://127.0.0.1:8080/api/v1'
  python "$root\tools\simulator\test_fullstack.py"
  $code = $LASTEXITCODE
  if ($code -eq 0) {
    Write-Host '--- latency (30 samples, simulated TA §9.1) ---'
    python "$root\tools\simulator\test_latency.py"
    if ($LASTEXITCODE -ne 0) { $code = $LASTEXITCODE }
  }
} finally {
  Stop-Process -Id $sim.Id -Force -ErrorAction SilentlyContinue
}
exit $code
