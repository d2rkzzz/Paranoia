$ErrorActionPreference = 'Stop'
$packageArgs = @{
  packageName    = 'paranoia'
  fileType       = 'exe'
  url64bit       = 'https://github.com/d2rkzzz/Paranoia/releases/download/v0.5.0/Paranoia_0.5.0_x64-setup.exe'
  checksum64     = '7A7D174CAF3A9B7A464A30ED806B918FE4221ACBB833FB8CB4D387458DCC5595'
  checksumType64 = 'sha256'
  silentArgs     = '/S'
  validExitCodes = @(0)
  softwareName   = 'Paranoia*'
}
Install-ChocolateyPackage @packageArgs
