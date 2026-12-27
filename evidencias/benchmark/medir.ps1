param([string]$match,[string]$label,[int]$secs=5)
Add-Type @'
using System;using System.Runtime.InteropServices;
public class C{[DllImport("kernel32")]static extern IntPtr OpenProcess(uint a,bool b,int c);[DllImport("kernel32")]static extern bool CloseHandle(IntPtr h);[DllImport("kernel32")]static extern bool QueryProcessCycleTime(IntPtr h,out ulong c);
public static ulong Get(int id){var h=OpenProcess(0x1000,false,id);ulong c;QueryProcessCycleTime(h,out c);CloseHandle(h);return c;}}
'@
$ps=Get-CimInstance Win32_Process | ? { "$($_.Name) $($_.CommandLine)" -match $match -and $_.Name -match '^(vivaz|wallpaper64|webwallpaper)' }
$ids=@($ps.ProcessId); $cy0=0;$c0=0; foreach($i in $ids){$cy0+=[C]::Get($i);$c0+=(Get-Process -Id $i).CPU}; $w=[Diagnostics.Stopwatch]::StartNew()
$s=Get-Counter '\GPU Engine(*)\Utilization Percentage','\GPU Process Memory(*)\Dedicated Usage' -SampleInterval 1 -MaxSamples $secs -ErrorAction SilentlyContinue
$dt=$w.Elapsed.TotalSeconds; $cy=0;$c=0;$r=0; foreach($i in $ids){$cy+=[C]::Get($i);$p=Get-Process -Id $i;$c+=$p.CPU;$r+=$p.WorkingSet64}
$g=0;$v=0;$m=0; foreach($x in $s){foreach($y in $x.CounterSamples){ $n=$y.InstanceName; foreach($i in $ids){ if($n -match "^pid_$($i)_"){ if($y.Path -match 'dedicated'){ $m+=$y.CookedValue } elseif($n -match 'engtype_3d'){ $g+=$y.CookedValue } else { $v+=$y.CookedValue } } }}}
$hz=(Get-ItemProperty 'HKLM:\HARDWARE\DESCRIPTION\System\CentralProcessor\0').'~MHz'
"{0}: GPU {1:N1}% video {2:N1}% | CPU {3:N0} Mciclos/s = {4:N2}% nucleo (amostrado {5:N1}%) | RAM {6:N0} | VRAM {7:N0} | procs {8}" -f $label,($g/$secs),($v/$secs),(($cy-$cy0)/$dt/1e6),(($cy-$cy0)/$dt/1e4/$hz),(($c-$c0)/$dt*100),($r/1MB),($m/$secs/1MB),$ids.Count
