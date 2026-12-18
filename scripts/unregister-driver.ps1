# Requires Administrator privileges (Run as Administrator)
# Unregisters SoundLink ASIO 64-bit COM DLL from Windows Registry.

$ErrorActionPreference = "Stop"

$isAdmin = ([Security.Principal.WindowsPrincipal] [Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
if (-not $isAdmin) {
    Start-Process powershell.exe -Verb RunAs -ArgumentList "-NoProfile -ExecutionPolicy Bypass -File `"$PSCommandPath`""
    exit 0
}

$clsid = "{D7A9E4B2-4F81-4C3A-9E12-7B5F8A2C1D01}"
$driverName = "SoundLink ASIO"

Remove-Item -Path "HKLM:\SOFTWARE\ASIO\$driverName" -Recurse -Force -ErrorAction SilentlyContinue
Remove-Item -Path "Registry::HKEY_CLASSES_ROOT\CLSID\$clsid" -Recurse -Force -ErrorAction SilentlyContinue

Write-Host "Driver '$driverName' berhasil dihapus dari registry." -ForegroundColor Green
Read-Host "Tekan Enter untuk menutup"
