# Generates CA + server cert (CN=localhost) into infra/certs/.
# NOTE: no $ErrorActionPreference='Stop' — PowerShell 5.1 turns native stderr into terminating errors.
# Prefer Git for Windows openssl: the Oracle Java-bundled openssl lacks openssl.cnf on this machine.
$openssl = @("$env:ProgramFiles\Git\mingw64\bin\openssl.exe", "$env:ProgramFiles\Git\usr\bin\openssl.exe") |
  Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $openssl) { $openssl = 'openssl' }
Write-Host "using openssl: $openssl"
$certs = Join-Path $PSScriptRoot '..\certs'
New-Item -ItemType Directory -Force -Path $certs | Out-Null
Push-Location $certs
try {
  if (-not (Test-Path ca.key)) {
    & $openssl genrsa -out ca.key 4096 | Out-Null
    & $openssl req -x509 -new -nodes -key ca.key -sha256 -days 3650 -out ca.crt -subj "/CN=SmartHome Local CA" | Out-Null
  }
  & $openssl genrsa -out server.key 2048 | Out-Null
  & $openssl req -new -key server.key -out server.csr -subj "/CN=localhost" | Out-Null
  "subjectAltName=DNS:localhost,IP:127.0.0.1" | Set-Content -Encoding ascii server.ext
  & $openssl x509 -req -in server.csr -CA ca.crt -CAkey ca.key -CAcreateserial -out server.crt -days 825 -sha256 -extfile server.ext | Out-Null
  Remove-Item server.csr, server.ext, ca.srl -ErrorAction SilentlyContinue
  foreach ($f in 'ca.crt','ca.key','server.crt','server.key') {
    if (-not (Test-Path $f)) { throw "missing $f after openssl run" }
  }
  Write-Host "certs written to $certs"
} finally { Pop-Location }
