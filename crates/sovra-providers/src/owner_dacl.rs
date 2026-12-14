//! Owner-only Windows access lists for private files.
//!
//! The allow/deny decision lives in `sovra_core::file_access` and runs on every
//! platform. Applying the list uses Windows' own access-control cmdlets because
//! this workspace forbids `unsafe`, which the raw security APIs require. The
//! script turns inheritance off and grants the current user only.

#[cfg(windows)]
use std::path::Path;

#[cfg(windows)]
use sovra_core::file_access::{grants_from_acl_lines, owner_only_file_access};

/// Replaces a file or directory access list with one allow entry for the
/// current user, and blocks inherited entries. `preserveInheritance` is false.
#[cfg(any(windows, test))]
pub(crate) const OWNER_ONLY_DACL_SCRIPT: &str = r"
$ErrorActionPreference = 'Stop'
$path = $env:SOVRA_PRIVATE_PATH
if ([string]::IsNullOrWhiteSpace($path)) { throw 'missing path' }
$item = Get-Item -LiteralPath $path -Force
$identity = [System.Security.Principal.WindowsIdentity]::GetCurrent().User
if ($item.PSIsContainer) {
    $acl = New-Object System.Security.AccessControl.DirectorySecurity
} else {
    $acl = New-Object System.Security.AccessControl.FileSecurity
}
$acl.SetAccessRuleProtection($true, $false)
$rule = New-Object System.Security.AccessControl.FileSystemAccessRule(
    $identity, 'FullControl', 'None', 'None', 'Allow')
$acl.AddAccessRule($rule)
Set-Acl -LiteralPath $path -AclObject $acl
";

/// Prints `owner=<sid>` and one `allow|sid` or `deny|sid` line per entry.
#[cfg(any(windows, test))]
pub(crate) const READ_DACL_SCRIPT: &str = r#"
$ErrorActionPreference = 'Stop'
$path = $env:SOVRA_PRIVATE_PATH
if ([string]::IsNullOrWhiteSpace($path)) { throw 'missing path' }
$owner = [System.Security.Principal.WindowsIdentity]::GetCurrent().User.Value
Write-Output "owner=$owner"
$acl = Get-Acl -LiteralPath $path
foreach ($ace in $acl.Access) {
    $sid = $ace.IdentityReference.Translate([System.Security.Principal.SecurityIdentifier]).Value
    $kind = if ($ace.AccessControlType -eq 'Allow') { 'allow' } else { 'deny' }
    Write-Output "$kind|$sid"
}
"#;

#[cfg(windows)]
fn run_script(script: &str, path: &Path) -> Result<String, String> {
    let path = path
        .as_os_str()
        .to_str()
        .ok_or_else(|| "Private file path is not valid Unicode.".to_owned())?;
    let output = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .env("SOVRA_PRIVATE_PATH", path)
        .output()
        .map_err(|_| "Could not set this file's Windows permissions.".to_owned())?;
    if !output.status.success() {
        return Err("Could not set this file's Windows permissions.".into());
    }
    String::from_utf8(output.stdout)
        .map_err(|_| "Could not read this file's Windows permissions.".to_owned())
}

/// Gives `path` an owner-only access list, then refuses it if that list still
/// grants anyone else.
#[cfg(windows)]
pub fn apply_owner_only_dacl(path: &Path) -> Result<(), String> {
    run_script(OWNER_ONLY_DACL_SCRIPT, path)?;
    require_owner_only_dacl(path)
}

/// Refuses a file whose access list grants any principal other than the owner.
#[cfg(windows)]
pub fn require_owner_only_dacl(path: &Path) -> Result<(), String> {
    let text = run_script(READ_DACL_SCRIPT, path)?;
    let lines: Vec<&str> = text.lines().collect();
    let owner = lines
        .iter()
        .find_map(|line| line.trim().strip_prefix("owner="))
        .unwrap_or("");
    if owner.is_empty() {
        return Err("Could not read this file's Windows permissions.".into());
    }
    let grants = grants_from_acl_lines(owner, &lines);
    if owner_only_file_access(&grants) {
        Ok(())
    } else {
        Err("Private files must be accessible only to their owner.".into())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_windows_access_list_disables_inheritance_and_names_only_the_owner() {
        let script = super::OWNER_ONLY_DACL_SCRIPT;
        assert!(script.contains("SetAccessRuleProtection($true, $false)"));
        assert!(script.contains("'FullControl', 'None', 'None', 'Allow'"));
        assert!(!script.to_ascii_lowercase().contains("everyone"));
        assert!(!script.contains("S-1-1-0"));
        assert!(!script.contains("S-1-5-11"));
        assert!(!script.contains("S-1-5-32-545"));
        assert!(super::READ_DACL_SCRIPT.contains("owner="));
    }
}
