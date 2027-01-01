# How does the newer Notepad behave when a file is opened while it already runs? Only looks at its own files
Add-Type -AssemblyName System.Windows.Forms, System.Drawing, UIAutomationClient, UIAutomationTypes
Add-Type @"
using System; using System.Text; using System.Collections.Generic; using System.Runtime.InteropServices;
public static class W { public delegate bool P(IntPtr h, IntPtr l);
[DllImport("user32.dll")] public static extern bool EnumWindows(P p, IntPtr l);
[DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
[DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
[DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
[DllImport("user32.dll")] public static extern void keybd_event(byte k,byte s,uint f,IntPtr e);
[DllImport("user32.dll")] public static extern bool SetCursorPos(int x,int y);
[DllImport("user32.dll")] public static extern void mouse_event(uint f,int x,int y,uint d,IntPtr e);
[StructLayout(LayoutKind.Sequential)] public struct R { public int l,t,r,b; }
[DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out R r);
[DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h,uint m,IntPtr w,IntPtr l);
[DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint p);
[DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
[DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetClassName(IntPtr h, StringBuilder s, int n);
public static List<string> All(){ var r=new List<string>(); EnumWindows((h,l)=>{ if(IsWindowVisible(h)){ uint p; GetWindowThreadProcessId(h,out p); var t=new StringBuilder(400); GetWindowText(h,t,400); var c=new StringBuilder(200); GetClassName(h,c,200); r.Add(h+"|"+p+"|"+c+"|"+t);} return true; }, IntPtr.Zero); return r; } }
"@
$clock=[Diagnostics.Stopwatch]::StartNew(); $D='C:\look'; New-Item -ItemType Directory -Force $D | Out-Null
function Say($t){ "[{0,5:n1}] {1}" -f $clock.Elapsed.TotalSeconds,$t }
function Wins { $ids=@(Get-Process notepad -ErrorAction SilentlyContinue).Id; [W]::All() | Where-Object { $ids -contains [int]($_.Split('|')[1]) } }
function Tabs { foreach($w in Wins){ $h=[IntPtr][long]$w.Split('|')[0]; if($w.Split('|')[2] -ne 'Notepad'){ continue }
  $t0=$clock.ElapsedMilliseconds; $e=[Windows.Automation.AutomationElement]::FromHandle($h)
  $c=New-Object Windows.Automation.PropertyCondition([Windows.Automation.AutomationElement]::ControlTypeProperty,[Windows.Automation.ControlType]::TabItem)
  $e.FindAll([Windows.Automation.TreeScope]::Descendants,$c) | ForEach-Object { "      tab: [$($_.Current.Name)] help [$($_.Current.HelpText)] status [$($_.Current.ItemStatus)] id [$($_.Current.AutomationId)]" }; "      (tabs read in $($clock.ElapsedMilliseconds-$t0) ms)" } }
$n=0; function Show($t){ Say $t; "      processes: " + ((Get-CimInstance Win32_Process -Filter "Name like '%otepad%'" | ForEach-Object { "$($_.ProcessId) parent $($_.ParentProcessId) $($_.ExecutablePath)" }) -join '; '); Wins | ForEach-Object { "      window: $_" }; Tabs
  $script:n++; $b=New-Object Drawing.Bitmap 1024,768; $g=[Drawing.Graphics]::FromImage($b); try { $g.CopyFromScreen(0,0,0,0,$b.Size); $b.Save("$D\$script:n.png") } catch { "      no picture: $_" } }
function Main { [IntPtr][long](Wins | Where-Object { $_.Split('|')[2] -eq 'Notepad' } | Select-Object -First 1).Split('|')[0] }
function Click { Get-Process StartMenuExperienceHost,SearchHost -ErrorAction SilentlyContinue | Stop-Process -Force; Start-Sleep -Milliseconds 700; [void][W]::SetForegroundWindow((Main)); $r=New-Object W+R; [void][W]::GetWindowRect((Main),[ref]$r); [void][W]::SetCursorPos($r.l+300,$r.t+300); [W]::mouse_event(2,0,0,0,[IntPtr]::Zero); [W]::mouse_event(4,0,0,0,[IntPtr]::Zero); Start-Sleep -Milliseconds 400 }
function Keys($k){ [Windows.Forms.SendKeys]::SendWait($k); Start-Sleep -Milliseconds 1200 }
$E='C:\harness\release\harness.exe'; $runs=@{}
# one `ghostex prompt-editor` in its own console, as an agent would start it
function Agent($n,$quick,$shell,$node){ $f="$D\$n.md"; Set-Content $f "text $n"; $env:QUICK=$quick; $env:SHELL_EXE=$shell; if(-not $shell){ Remove-Item Env:SHELL_EXE -ErrorAction SilentlyContinue }
  $p=if($node){ $x=@((Resolve-Path .\agent.js).Path,$E,$f); if($node -eq 'raw'){ $x+='raw' }; Start-Process (Get-Command node.exe).Source -ArgumentList $x -PassThru } else { Start-Process $E -ArgumentList 'prompt-editor',$f -PassThru }; $null=$p.Handle; $runs[$n]=$p; $env:QUICK=$null; $env:SHELL_EXE=$null; Start-Sleep 6; State "call for $n" }
function State($t){ Say $t; $runs.Keys | Sort-Object | ForEach-Object { "      $($_): file [$((Get-Content -Raw "$D\$_.md").Trim())], agent " + $(if($runs[$_].HasExited){ "GOES ON, code $($runs[$_].ExitCode)" } else { 'waits' }) }; Wins | Where-Object { $_.Split('|')[2] -eq 'Notepad' } | ForEach-Object { "      window: $_" } }
function Write-In($t){ Click; Keys "^{HOME}$t " }
function CloseWindow { [void][W]::PostMessage((Main),0x10,[IntPtr]::Zero,[IntPtr]::Zero); Start-Sleep 4 }
function ToConsole($k){ $w=[W]::All() | Where-Object { $_ -like '*harness.exe*' -or $_ -like '*VIM*' -or $_ -like '*node.exe*' } | Select-Object -First 1; "      console: $w"; if($w){ [W]::keybd_event(0x12,0,0,[IntPtr]::Zero); [W]::keybd_event(0x12,0,2,[IntPtr]::Zero); [void][W]::SetForegroundWindow([IntPtr][long]$w.Split('|')[0]); Start-Sleep -Milliseconds 500; $script:n++; $b=New-Object Drawing.Bitmap 1024,768; $g=[Drawing.Graphics]::FromImage($b); $g.CopyFromScreen(0,0,0,0,$b.Size); $b.Save("$D\$script:n.png"); Keys $k; Start-Sleep 4 } }
function Open($f){ $s=$clock.Elapsed.TotalSeconds; $p=Start-Process notepad.exe -ArgumentList "`"$f`"" -PassThru; $null=$p.Handle; if($p.WaitForExit(6000)){ Say "start of $(Split-Path -Leaf $f) ENDED after $([math]::Round($clock.Elapsed.TotalSeconds-$s,2)) s, code $($p.ExitCode)" } else { Say "start of $(Split-Path -Leaf $f) still runs after 6 s, pid $($p.Id)" } }
# a fresh sign-in: wait for the newer Notepad to be set up, and close the first-run page that covers the screen
for($i=0;$i -lt 120 -and -not (Test-Path "$env:LOCALAPPDATA\Microsoft\WindowsApps\notepad.exe");$i++){ Start-Sleep 1 }
Say "notepad alias there: $(Test-Path "$env:LOCALAPPDATA\Microsoft\WindowsApps\notepad.exe")"
Get-Process WWAHost,UserOOBEBroker,CloudExperienceHost* -ErrorAction SilentlyContinue | ForEach-Object { "      closing $($_.ProcessName)"; Stop-Process -Id $_.Id -Force }; Start-Sleep 3
Set-Content "$D\warm.md" 'warm'; for($i=0;$i -lt 8;$i++){ $p=Start-Process notepad.exe -ArgumentList "$D\warm.md" -PassThru; Start-Sleep 4; $new=@(Get-Process notepad -ErrorAction SilentlyContinue | Where-Object Path -like '*WindowsApps*'); if($new){ break }; Get-Process notepad -ErrorAction SilentlyContinue | Stop-Process -Force }
Show "newer Notepad up after $i tries"; Get-Process notepad -ErrorAction SilentlyContinue | Stop-Process -Force; Start-Sleep 2
Start-Process explorer.exe "shell:AppsFolder\Microsoft.WindowsNotepad_8wekyb3d8bbwe!App"; Start-Sleep 4; Click
Agent 'g' '1'; Write-In 'hops'; ToConsole '{ENTER}'; State 'g: Enter before saving (expect: waits)'; Click; Keys '^s'; ToConsole '{ENTER}'; State 'g: saved, Enter (expect: hops, goes on)'
$env:EDITOR_CMD="'C:\Program Files\Git\usr\bin\vim.exe'"; Agent 'h'; $env:EDITOR_CMD=$null; ToConsole 'iyeast {ESC}'; $s=$clock.ElapsedMilliseconds; $w=[W]::All() | Where-Object { $_ -like '*VIM*' -or $_ -like '*harness.exe*' -or $_ -like '*VIM*' } | Select-Object -First 1; "      console: $w"; [void][W]::SetForegroundWindow([IntPtr][long]$w.Split('|')[0]); [Windows.Forms.SendKeys]::SendWait(':wq{ENTER}'); $s=$clock.ElapsedMilliseconds; [void]$runs['h'].WaitForExit(15000); State "h: vim, back $($clock.ElapsedMilliseconds-$s) ms after :wq (expect: yeast, goes on)"
Agent 'i'; Write-In 'barley'; Keys '^s'; Keys '^w'; Start-Sleep 2; State 'i: as before, tab closed (expect: barley, goes on)'
Agent 'a'; Write-In 'oat'; State 'a typed'; Keys '^s'; State 'a saved'; Keys '^w'; Start-Sleep 2; State 'a: tab closed (expect: oat, goes on)'
Agent 'b'; Write-In 'corn'; CloseWindow; State 'b: window closed, not saved (expect: waits)'; ToConsole '^g'; State 'b: Ctrl+G (expect: Notepad is back with *b)'; Click; Keys '^s'; Keys '^w'; Start-Sleep 2; State 'b: saved, tab closed (expect: corn, goes on)'
Agent 'c'; Write-In 'bean'; CloseWindow; ToConsole '{ESC}'; State 'c: closed, not saved, Esc (expect: old text, goes on)'
Agent 'd' '1'; State 'd: a start that ends at once (expect: waits)'; Write-In 'rice'; Keys '^s'; State 'd saved (expect: waits)'; CloseWindow; State 'd: window closed (expect: rice, goes on)'
Agent 'e' '1'; Write-In 'malt'; Keys '^s'; ToConsole '{ENTER}'; State 'e: saved, Enter in the terminal (expect: malt, goes on)'
Agent 'f' $null 'pwsh.exe'; Write-In 'wheat'; Keys '^s'; State 'f: PowerShell 7, saved (expect: waits)'; Keys '^w'; Start-Sleep 2; State 'f: tab closed (expect: wheat, goes on)'
function KeysGot($n){ if(Test-Path "$D\$n.md.keys"){ "      $($n): " + (Get-Content -Raw "$D\$n.md.keys") } else { "      $($n): no key list" } }
Agent 'j' $null $null 'node'; Write-In 'pear'; CloseWindow; State 'j: agent like Claude, window closed unsaved (expect: waits)'; ToConsole '^g'; Say "in front after Ctrl+G: $([W]::All() | Where-Object { $_.Split('|')[0] -eq [string][W]::GetForegroundWindow() })"; Click; Keys '^s'; Keys '^w'; Start-Sleep 4; State 'j: saved, tab closed (expect: pear, goes on)'; KeysGot 'j'
Agent 'k' $null $null 'node'; Write-In 'plum'; CloseWindow; ToConsole '{ESC}'; Start-Sleep 2; State 'k: unsaved, Esc (expect: old text, goes on)'; KeysGot 'k'
Agent 'l' '1' $null 'raw'; Write-In 'fig'; ToConsole '{UP}'; State 'l: terminal left in key-sequence mode, arrow key (expect: waits)'; Click; Keys '^s'; ToConsole '{ENTER}'; Start-Sleep 2; State 'l: saved, Enter (expect: fig, goes on)'; KeysGot 'l'
Agent 'n' '1' $null 'raw'; Write-In 'lime'; ToConsole '{ESC}'; Start-Sleep 2; State 'n: same mode, a real Esc (expect: old text, goes on)'
CloseWindow; Get-Process notepad -ErrorAction SilentlyContinue | Stop-Process -Force; Start-Sleep 2
Agent 'm'; State 'm: FIRST Notepad, old tabs come back'; Write-In 'date'; Keys '^s'; Keys '^w'; Start-Sleep 3; State 'm: saved, only its tab closed (expect: date, goes on)'
$adv='HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced'; Say "HideFileExt was: [$((Get-ItemProperty $adv -ErrorAction SilentlyContinue).HideFileExt)]"; Set-ItemProperty $adv HideFileExt 1 -Type DWord; Get-Process explorer,notepad -ErrorAction SilentlyContinue | Stop-Process -Force; Start-Sleep 6
Agent 'o'; State 'o: endings hidden in Explorer'; Write-In 'kiwi'; CloseWindow; State 'o: window closed unsaved (expect: waits)'; ToConsole '{ESC}'; State 'o: Esc (expect: old text, goes on)'
