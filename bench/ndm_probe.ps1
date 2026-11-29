# Reads NDM's progress window and prints "<elapsed seconds> <downloaded MiB>" lines.
# Usage: powershell -NoProfile -File bench/ndm_probe.ps1 -Seconds 25 -FileName 1GB.zip
param([int]$Seconds = 25, [string]$FileName = "1GB.zip")
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
$A = [System.Windows.Automation.AutomationElement]
$root = $A::RootElement
$units = @{ "KB" = 1 / 1024; "MB" = 1; "GB" = 1024 }
$clock = [Diagnostics.Stopwatch]::StartNew()
while ($clock.Elapsed.TotalSeconds -le $Seconds) {
    $t = [math]::Round($clock.Elapsed.TotalSeconds, 1)
    $win = $root.FindAll([System.Windows.Automation.TreeScope]::Children, [System.Windows.Automation.Condition]::TrueCondition) |
        Where-Object { $_.Current.ClassName -eq "NeatDownloadWindow" -and $_.Current.Name -like "*$FileName" } | Select-Object -First 1
    if (-not $win) { if ($seen) { "$t done"; break } else { Start-Sleep -Seconds 1; continue } }
    $seen = $true
    $panes = @($win.FindAll([System.Windows.Automation.TreeScope]::Descendants, [System.Windows.Automation.Condition]::TrueCondition) | ForEach-Object { $_.Current.Name })
    $i = [array]::IndexOf($panes, "Downloaded")
    if ($i -ge 0 -and $panes[$i + 1] -match "^([\d.]+) (KB|MB|GB)") { "$t $([double]$Matches[1] * $units[$Matches[2]])" }
    Start-Sleep -Milliseconds 500
}
