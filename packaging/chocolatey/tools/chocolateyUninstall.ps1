$ErrorActionPreference = 'Stop'
$key = Get-UninstallRegistryKey -SoftwareName 'Paranoia*' | Select-Object -First 1
if ($key) {
  Uninstall-ChocolateyPackage -PackageName 'paranoia' -FileType 'exe' -SilentArgs '/S' -ValidExitCodes @(0) -File $key.UninstallString.Trim('"')
}
