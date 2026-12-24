<#
.SYNOPSIS
  Sample Paranoia + its WebView2 GPU child separately and write a JSON artifact.
.EXAMPLE
  powershell -ExecutionPolicy Bypass -File tools\bench.ps1 -State collapsed-glass-on -Seconds 300
  powershell -ExecutionPolicy Bypass -File tools\bench.ps1 -State open-spotlight -Seconds 60
  States (manual tags, set the app up first): collapsed-paused, collapsed-playing,
  collapsed-glass-on, collapsed-glass-off, energy-saver-on, open-spotlight.
#>
param(
  [Parameter(Mandatory = $true)][string]$State,
  [int]$Seconds = 300,
  [int]$IntervalSeconds = 5,
  [string]$OutDir = "docs"
)
$ErrorActionPreference = "Stop"

$roots = @(Get-CimInstance Win32_Process -Filter "Name='paranoia.exe'")
if ($roots.Count -ne 1) { throw "Expected exactly 1 paranoia.exe, found $($roots.Count). Close extras / start Paranoia first." }
$root = $roots[0]

function Get-Tree([int]$ParentId) {
  $kids = @(Get-CimInstance Win32_Process -Filter "ParentProcessId=$ParentId")
  foreach ($k in $kids) { $k; Get-Tree $k.ProcessId }
}
$tree = @(Get-Tree $root.ProcessId)
$gpu = @($tree | Where-Object { $_.Name -eq 'msedgewebview2.exe' -and $_.CommandLine -match '--type=gpu-process' })
if ($gpu.Count -ne 1) { throw "Expected exactly 1 WebView2 GPU child under paranoia.exe, found $($gpu.Count)." }

$targets = @(
  @{ Label = 'paranoia'; Id = [int]$root.ProcessId },
  @{ Label = 'webview2-gpu'; Id = [int]$gpu[0].ProcessId }
)
$cores = [Environment]::ProcessorCount
$samples = @()
$deadline = (Get-Date).AddSeconds($Seconds)
$prev = @{}
while ((Get-Date) -lt $deadline) {
  Start-Sleep -Seconds $IntervalSeconds
  foreach ($t in $targets) {
    $p = Get-Process -Id $t.Id -ErrorAction SilentlyContinue
    if (-not $p) { throw "$($t.Label) (pid $($t.Id)) exited during the bench." }
    $cpuSec = $p.TotalProcessorTime.TotalSeconds
    $cpuPct = $null
    if ($prev.ContainsKey($t.Label)) {
      $cpuPct = [math]::Round((($cpuSec - $prev[$t.Label]) / $IntervalSeconds / $cores) * 100, 3)
    }
    $prev[$t.Label] = $cpuSec
    $gpuPct = $null
    try {
      $c = Get-Counter "\GPU Engine(pid_$($t.Id)*engtype_3D)\Utilization Percentage" -ErrorAction Stop
      $gpuPct = [math]::Round(($c.CounterSamples | Measure-Object CookedValue -Sum).Sum, 3)
    } catch { $gpuPct = $null }
    $samples += [pscustomobject]@{
      t = (Get-Date).ToUniversalTime().ToString('o'); label = $t.Label; pid = $t.Id
      cpuPct = $cpuPct; workingSetMB = [math]::Round($p.WorkingSet64 / 1MB, 2)
      privateMB = [math]::Round($p.PrivateMemorySize64 / 1MB, 2); gpu3dPct = $gpuPct
    }
  }
}

function Stats($vals) {
  $v = @($vals | Where-Object { $null -ne $_ } | Sort-Object)
  if ($v.Count -eq 0) { return $null }
  [pscustomobject]@{
    avg = [math]::Round(($v | Measure-Object -Average).Average, 3)
    p95 = $v[[math]::Min($v.Count - 1, [math]::Floor($v.Count * 0.95))]
    max = $v[-1]
  }
}
$summary = @{}
foreach ($t in $targets) {
  $rows = @($samples | Where-Object label -eq $t.Label)
  $summary[$t.Label] = [pscustomobject]@{
    cpuPct = Stats $rows.cpuPct; workingSetMB = Stats $rows.workingSetMB
    privateMB = Stats $rows.privateMB; gpu3dPct = Stats $rows.gpu3dPct
  }
}
$os = Get-CimInstance Win32_OperatingSystem
$artifact = [pscustomobject]@{
  state = $State; timestamp = (Get-Date).ToUniversalTime().ToString('o')
  seconds = $Seconds; intervalSeconds = $IntervalSeconds; cores = $cores
  os = "$($os.Caption) build $($os.BuildNumber)"
  displays = @(Get-CimInstance Win32_VideoController | ForEach-Object { $_.Name })
  note = 'gpu3dPct null = counter unavailable without admin on this PC'
  summary = $summary; samples = $samples
}
New-Item -ItemType Directory -Force $OutDir | Out-Null
$file = Join-Path $OutDir ("bench-$State-" + (Get-Date -Format 'yyyyMMdd-HHmmss') + ".json")
$artifact | ConvertTo-Json -Depth 6 | Set-Content -Encoding UTF8 $file
Write-Host "Wrote $file"
$summary | ConvertTo-Json -Depth 4
