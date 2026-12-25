//! The kinds of file Windows runs, installs or takes settings from when it opens them.

/// The kinds Outlook blocks as attachments, <https://support.microsoft.com/en-us/outlook/blocked-attachments-in-outlook>,
/// the app packages App Installer opens, and Remote Desktop's `rdp`, which can hand this computer's drives to the one it connects to
/// (<https://learn.microsoft.com/en-us/azure/virtual-desktop/rdp-properties>).
const KINDS: &str = "ade adp apk app appcontent-ms application appref-ms appx asp aspx asx bas bat bgi cab cdxml cer chm cmd cnt com cpl crt csh der \
    diagcab exe fxp gadget grp hlp hpj hta htc img inf ins iso isp its jar jnlp js jse ksh library-ms lnk mad maf mag mam maq mar mas mat mau mav maw mcf \
    mda mdb mde mdt mdw mdz msc mht mhtml msh msh1 msh2 mshxml msh1xml msh2xml msi msp mst msu ops osd pcd pif pl plg prf prg printerexport ps1 ps1xml \
    ps2 ps2xml psc1 psc2 psd1 psdm1 pssc pst py pyc pyo pyw pyz pyzw reg scf scr sct search-ms settingcontent-ms shb shs theme tmp udl url vb vbe vbp vbs \
    vhd vhdx vsmacros vsw webpnp website ws wsb wsc wsf wsh xbap xll xnk \
    appinstaller appxbundle msix msixbundle rdp";

/// Whether Windows would run or install a file of the kind `extension` (without its dot) when it opens it: one of
/// `KINDS`, or one `path_ext` lists, the value of `PATHEXT`: the kinds this computer starts as programs. A file with no
/// kind counts too: asked to open `notes`, Windows starts a `notes.exe` beside it
/// (<https://devblogs.microsoft.com/oldnewthing/20041118-00/?p=37263>), and it has no app for one anyway.
pub fn windows_runs(extension: &str, path_ext: &str) -> bool {
    let is = |kind: &str| kind.eq_ignore_ascii_case(extension);
    extension.is_empty() || KINDS.split_ascii_whitespace().any(is) || path_ext.split(';').filter_map(|kind| kind.trim().strip_prefix('.')).any(is)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kind_windows_starts_is_known_and_a_document_is_not_one() {
        for kind in ["com", "SCR", "pif", "js", "jse", "vbe", "wsf", "wsh", "hta", "msc", "cpl", "reg", "msp", "mst", "application", "appref-ms", "msix", "appx", "AppInstaller", "chm", "scf", "url", "search-ms", "py", "rdp"] {
            assert!(windows_runs(kind, ""), "{kind}");
        }
        for kind in ["png", "pdf", "txt", "md", "html", "docx", "csv", "zip"] {
            assert!(!windows_runs(kind, ".COM;.EXE;"), "{kind}");
        }
        assert!(windows_runs("", ".COM;.EXE;"), "a program of the same name beside it");
        assert!(windows_runs("rb", ".COM; .RB;.RBW") && !windows_runs("rb", ".COM"), "what this computer adds");
    }
}
