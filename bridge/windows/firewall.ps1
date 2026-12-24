<#
.SYNOPSIS
  Creates, shows or removes one inbound firewall rule for the tdl bridge. Run in PowerShell as administrator.
.EXAMPLE
  .\firewall.ps1 -Action Create -Laptop 192.168.1.101 -Address 192.168.1.100 -Port 9876
  .\firewall.ps1 -Action Inspect
  .\firewall.ps1 -Action Remove
#>
[CmdletBinding(SupportsShouldProcess = $true)]
param(
    [Parameter(Mandatory = $true)][ValidateSet('Create', 'Inspect', 'Remove')][string]$Action,
    [ipaddress]$Laptop,
    [ipaddress]$Address,
    [ValidateRange(1024, 65535)][int]$Port = 9876
)
$ErrorActionPreference = 'Stop'
$name = 'tdl-bridge-inbound'

function Show-Rule {
    $rule = Get-NetFirewallRule -Name $name -ErrorAction SilentlyContinue
    if (-not $rule) { Write-Output "There is no rule $name."; return }
    $a = $rule | Get-NetFirewallAddressFilter
    $p = $rule | Get-NetFirewallPortFilter
    [pscustomobject]@{
        Name = $rule.Name; Enabled = $rule.Enabled; Action = $rule.Action; Profile = $rule.Profile
        Protocol = $p.Protocol; LocalPort = $p.LocalPort; LocalAddress = $a.LocalAddress; RemoteAddress = $a.RemoteAddress
    } | Format-List
}

switch ($Action) {
    'Create' {
        if (-not $Laptop -or -not $Address) { throw 'Create needs -Laptop and -Address.' }
        if (Get-NetFirewallRule -Name $name -ErrorAction SilentlyContinue) { throw "The rule $name exists. Remove it first." }
        if (-not (Get-NetIPAddress -IPAddress $Address -ErrorAction SilentlyContinue)) { throw "This computer has no address $Address." }
        $network = Get-NetConnectionProfile -InterfaceIndex (Get-NetIPAddress -IPAddress $Address).InterfaceIndex
        if ($network.NetworkCategory -ne 'Private') {
            Write-Warning "The network '$($network.Name)' is $($network.NetworkCategory). The rule works on private networks only. Change the category in Settings if this is your home network."
        }
        if ($PSCmdlet.ShouldProcess("$Address`:$Port from $Laptop", 'Allow inbound TCP')) {
            New-NetFirewallRule -Name $name -DisplayName 'tdl bridge (one laptop)' -Direction Inbound -Action Allow -Protocol TCP `
                -LocalAddress $Address.ToString() -LocalPort $Port -RemoteAddress $Laptop.ToString() -Profile Private | Out-Null
        }
        Show-Rule
    }
    'Inspect' {
        Show-Rule
        # Windows may have added rules for the whole program when it first asked. They are wider than the one above.
        $wide = Get-NetFirewallApplicationFilter | Where-Object { $_.Program -like '*TouchDesigner*' } | Get-NetFirewallRule |
            Where-Object { $_.Direction -eq 'Inbound' -and $_.Enabled -eq 'True' }
        if ($wide) {
            Write-Warning 'These rules apply to TouchDesigner as a whole. An Allow rule lets other computers reach the port; a Block rule wins over the rule of the bridge.'
            $wide | Select-Object DisplayName, Action, Profile | Format-Table -AutoSize
        }
    }
    'Remove' {
        if (Get-NetFirewallRule -Name $name -ErrorAction SilentlyContinue) {
            if ($PSCmdlet.ShouldProcess($name, 'Remove rule')) { Remove-NetFirewallRule -Name $name }
        }
        Show-Rule
    }
}
