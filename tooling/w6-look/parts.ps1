# TEST ONLY: the published Windows parts on a real Windows computer: checksum, Certum signature with a time stamp, and that Windows loads them. No secret
param([string]$Records, [string]$Platform)
$bad = 0; $W = "$env:RUNNER_TEMP\w6"; New-Item -ItemType Directory -Force $W | Out-Null; $d = (Get-Content -Raw $Records | ConvertFrom-Json).components
foreach ($c in $d.PSObject.Properties) { $n = $c.Name; $r = $c.Value.platforms.$Platform; if (-not $r) { $r = $c.Value.platforms.any }; if (-not $r) { continue }
  $f = "$W\$($r.assetName)"; Invoke-WebRequest "https://github.com/maddada/ghostex-components/releases/download/$($c.Value.downloadTag)/$($r.assetName)" -OutFile $f -UseBasicParsing
  $h = (Get-FileHash $f).Hash.ToLower(); $ok = $h -eq $r.sha256 -and (Get-Item $f).Length -eq $r.sizeBytes; if (-not $ok) { $bad++ }; "W6 $Platform $n checksum $(if ($ok) { 'PASS' } else { 'FAIL' })"
  $o = "$W\$n"; New-Item -ItemType Directory -Force $o | Out-Null; & "$env:ProgramFiles\Git\usr\bin\bash.exe" -lc "tar -xJf `"`$(cygpath '$f')`" -C `"`$(cygpath '$o')`""
  foreach ($x in Get-ChildItem $o -Recurse -Include *.exe, *.dll) { $s = Get-AuthenticodeSignature $x.FullName; $ok = $s.Status -eq 'Valid' -and $s.SignerCertificate.Thumbprint -eq 'E81BEDC91DEA38C8BB2DA3651E161ADA280B6734' -and $s.TimeStamperCertificate; if (-not $ok) { $bad++ }
    "W6 $Platform $($x.Name) signature $(if ($ok) { 'PASS' } else { 'FAIL' }) $($s.Status) | $($s.SignerCertificate.Subject.Split(',')[0]) | time stamp $([bool]$s.TimeStamperCertificate)"
    if ($x.Extension -eq '.dll') { try { $p = [System.Runtime.InteropServices.NativeLibrary]::Load($x.FullName); "W6 $Platform $($x.Name) loads PASS" } catch { $bad++; "W6 $Platform $($x.Name) loads FAIL $($_.Exception.Message)" } }
    elseif ($x.Name -eq 'ghostex-screen.exe') { $p = Start-Process $x.FullName -ArgumentList '--help' -PassThru -RedirectStandardOutput "$W\o.txt" -RedirectStandardError "$W\e.txt"; if (-not $p.WaitForExit(8000)) { $p.Kill(); "W6 $Platform $($x.Name) starts PASS (still running after 8 s)" } else { "W6 $Platform $($x.Name) starts: exit $($p.ExitCode) | $((Get-Content "$W\o.txt", "$W\e.txt" | Select-Object -First 2) -join ' | ')" } } } }
"W6 $Platform problems: $bad"; exit $bad
