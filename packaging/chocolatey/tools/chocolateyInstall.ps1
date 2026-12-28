$ErrorActionPreference = 'Stop'
# Ask ShellGuard to restore the Windows taskbar before Paranoia.exe is
# replaced or removed; a force-killed guard never runs its restore.
try {
  Add-Type -Namespace Paranoia -Name Guard -MemberDefinition @'
[DllImport("kernel32.dll", CharSet = CharSet.Unicode)]
public static extern System.IntPtr OpenEvent(uint access, bool inherit, string name);
[DllImport("kernel32.dll")]
public static extern bool SetEvent(System.IntPtr handle);
[DllImport("kernel32.dll")]
public static extern bool CloseHandle(System.IntPtr handle);
'@
  $ev = [Paranoia.Guard]::OpenEvent(0x0002, $false, 'Local\ParanoiaShellGuardRestore')
  if ($ev -ne [System.IntPtr]::Zero) {
    [void][Paranoia.Guard]::SetEvent($ev)
    [void][Paranoia.Guard]::CloseHandle($ev)
    Start-Sleep -Seconds 2
  }
} catch { }
$packageArgs = @{
  packageName    = 'paranoia'
  fileType       = 'exe'
  url64bit       = 'https://github.com/d2rkzzz/Paranoia/releases/download/v0.5.2/Paranoia_0.5.2_x64-setup.exe'
  checksum64     = '67630624823956881E8FC8873F748D7EDF1E37BE87215642DC2C5C9EAA485F80'
  checksumType64 = 'sha256'
  silentArgs     = '/S'
  validExitCodes = @(0)
  softwareName   = 'Paranoia*'
}
Install-ChocolateyPackage @packageArgs
