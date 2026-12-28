<#
.SYNOPSIS
    Adds or removes a directory entry in the current user's PATH.

.DESCRIPTION
    Called by the Dotterm NSIS installer/uninstaller. Modifies
    HKCU\Environment\Path (the per-user PATH matching the per-user install
    scope) while preserving existing entries, their order and the registry
    value type (REG_EXPAND_SZ / REG_SZ). Entries are compared
    case-insensitively after trimming whitespace, surrounding quotes and
    trailing directory separators, so the operation is idempotent and does not
    duplicate an existing entry. Changes are broadcast with
    WM_SETTINGCHANGE ("Environment") so newly opened terminals pick up PATH
    without a relogin.

    Usage:
      powershell.exe -NoProfile -ExecutionPolicy Bypass -File dotterm-path-env.ps1 add "C:\path\bin"
      powershell.exe -NoProfile -ExecutionPolicy Bypass -File dotterm-path-env.ps1 remove "C:\path\bin"
#>
param(
    [Parameter(Mandatory = $true, Position = 0)]
    [ValidateSet('add', 'remove')]
    [string]$Action,
    [Parameter(Mandatory = $true, Position = 1)]
    [string]$Directory
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

function Normalize-PathEntry([string]$Entry) {
    $value = $Entry.Trim()
    if ($value.Length -ge 2 -and $value.StartsWith('"') -and $value.EndsWith('"')) {
        $value = $value.Substring(1, $value.Length - 2).Trim()
    }
    return $value.TrimEnd([char[]]@('\', '/'))
}

function Send-EnvironmentChange {
    if (-not ('Dotterm.EnvBroadcast' -as [type])) {
        $source = @'
using System;
using System.Runtime.InteropServices;

namespace Dotterm {
    public static class EnvBroadcast {
        [DllImport("user32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
        private static extern IntPtr SendMessageTimeout(
            IntPtr hWnd, uint Msg, UIntPtr wParam, string lParam,
            uint fuFlags, uint uTimeout, out UIntPtr lpdwResult);

        public static void Notify() {
            UIntPtr result;
            // HWND_BROADCAST, WM_SETTINGCHANGE, lParam="Environment", SMTO_ABORTIFHUNG, 5s timeout.
            SendMessageTimeout(new IntPtr(0xffff), 0x001A, UIntPtr.Zero, "Environment", 0x0002, 5000, out result);
        }
    }
}
'@
        Add-Type -TypeDefinition $source -Language CSharp
    }
    [Dotterm.EnvBroadcast]::Notify()
}

$target = Normalize-PathEntry $Directory
if ([string]::IsNullOrEmpty($target)) {
    Write-Output 'ERROR: empty directory argument'
    exit 2
}

$currentUser = [Microsoft.Win32.Registry]::CurrentUser
$envKey = $currentUser.OpenSubKey('Environment', $true)
if ($null -eq $envKey) {
    $envKey = $currentUser.CreateSubKey('Environment')
}

try {
    $names = @($envKey.GetValueNames())
    $pathName = $null
    foreach ($name in $names) {
        if ($name -ieq 'Path') {
            $pathName = $name
            break
        }
    }
    $hasPath = $null -ne $pathName
    $raw = ''
    $kind = [Microsoft.Win32.RegistryValueKind]::ExpandString
    if ($hasPath) {
        $raw = [string]$envKey.GetValue($pathName, '', [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
        $valueKind = $envKey.GetValueKind($pathName)
        if ($valueKind -eq [Microsoft.Win32.RegistryValueKind]::String -or
            $valueKind -eq [Microsoft.Win32.RegistryValueKind]::ExpandString) {
            $kind = $valueKind
        }
    } else {
        $pathName = 'Path'
    }
    if ($null -eq $raw) {
        $raw = ''
    }

    if ($Action -eq 'add') {
        $exists = $false
        if ($raw.Length -gt 0) {
            foreach ($part in $raw.Split(';')) {
                if ((Normalize-PathEntry $part) -ieq $target) {
                    $exists = $true
                    break
                }
            }
        }
        if ($exists) {
            Write-Output "PATH already contains $Directory"
            exit 0
        }
        if ($raw.Length -eq 0) {
            $updated = $Directory
        } elseif ($raw.EndsWith(';')) {
            $updated = "$raw$Directory"
        } else {
            $updated = "$raw;$Directory"
        }
        $envKey.SetValue($pathName, $updated, $kind)
    } else {
        if (-not $hasPath -or $raw.Length -eq 0) {
            Write-Output "PATH does not contain $Directory"
            exit 0
        }
        $kept = New-Object System.Collections.Generic.List[string]
        $removed = $false
        foreach ($part in $raw.Split(';')) {
            if ((Normalize-PathEntry $part) -ieq $target) {
                $removed = $true
            } else {
                $kept.Add($part)
            }
        }
        if (-not $removed) {
            Write-Output "PATH does not contain $Directory"
            exit 0
        }
        $updated = ($kept -join ';').TrimEnd(';')
        if ($updated.Length -eq 0) {
            $envKey.DeleteValue($pathName, $false)
        } else {
            $envKey.SetValue($pathName, $updated, $kind)
        }
    }

    Send-EnvironmentChange
    Write-Output "PATH updated ($Action $Directory)"
    exit 0
} finally {
    if ($null -ne $envKey) {
        $envKey.Close()
    }
}
