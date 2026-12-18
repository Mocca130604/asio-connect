# Requires Administrator privileges (Run as Administrator)
# Registers SoundLink ASIO 64-bit COM DLL into Windows ASIO Registry.

$ErrorActionPreference = "Stop"

$isAdmin = ([Security.Principal.WindowsPrincipal] [Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
if (-not $isAdmin) {
    Write-Host "Meminta izin Administrator (UAC) untuk mendaftarkan driver SoundLink ASIO..." -ForegroundColor Yellow
    Start-Process powershell.exe -Verb RunAs -ArgumentList "-NoProfile -ExecutionPolicy Bypass -File `"$PSCommandPath`""
    exit 0
}

$repoRoot = Split-Path -Parent $PSScriptRoot
$dllPath = Join-Path $repoRoot "target\release\soundlink_asio_driver.dll"
if (-not (Test-Path $dllPath)) {
    $dllPath = Join-Path $repoRoot "target\debug\soundlink_asio_driver.dll"
}
if (-not (Test-Path $dllPath)) {
    Write-Error "soundlink_asio_driver.dll tidak ditemukan. Jalankan 'cargo build --release' terlebih dahulu."
}

$clsid = "{D7A9E4B2-4F81-4C3A-9E12-7B5F8A2C1D01}"
$driverName = "SoundLink ASIO"

# 1. Register COM CLSID (64-bit)
$clsidKey = "Registry::HKEY_CLASSES_ROOT\CLSID\$clsid"
$inprocKey = "$clsidKey\InprocServer32"
New-Item -Path $clsidKey -Force | Out-Null
Set-ItemProperty -Path $clsidKey -Name "(Default)" -Value $driverName
New-Item -Path $inprocKey -Force | Out-Null
Set-ItemProperty -Path $inprocKey -Name "(Default)" -Value $dllPath
Set-ItemProperty -Path $inprocKey -Name "ThreadingModel" -Value "Apartment"

# 2. Register under HKLM\SOFTWARE\ASIO
$asioKey = "HKLM:\SOFTWARE\ASIO\$driverName"
New-Item -Path $asioKey -Force | Out-Null
Set-ItemProperty -Path $asioKey -Name "CLSID" -Value $clsid
Set-ItemProperty -Path $asioKey -Name "Description" -Value $driverName

Write-Host ""
Write-Host "BERHASIL! Driver '$driverName' terdaftar." -ForegroundColor Green
Write-Host "DLL   : $dllPath"
Write-Host "CLSID : $clsid"
Write-Host ""
Write-Host "Sekarang buka DAW / Amp Sim kamu dan pilih driver 'SoundLink ASIO'!" -ForegroundColor Cyan
Read-Host "Tekan Enter untuk menutup"
