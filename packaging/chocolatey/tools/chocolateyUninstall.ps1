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
$key = Get-UninstallRegistryKey -SoftwareName 'Paranoia*' | Select-Object -First 1
if ($key) {
  Uninstall-ChocolateyPackage -PackageName 'paranoia' -FileType 'exe' -SilentArgs '/S' -ValidExitCodes @(0) -File $key.UninstallString.Trim('"')
}
