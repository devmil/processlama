"""Source contract for how ProcessLama appears in the Windows shell.

The checks run everywhere; the installed MSI on a Windows desktop remains the
acceptance test for the icon and the absent console.
"""

from pathlib import Path
import unittest
import xml.etree.ElementTree as ET

ROOT = Path(__file__).resolve().parents[2]
WIX = "{http://wixtoolset.org/schemas/v4/wxs}"


class WindowsShellTest(unittest.TestCase):
    def test_executable_is_a_gui_program(self):
        main = (ROOT / "rust-core/desktop/app/src/main.rs").read_text(encoding="utf-8")
        # A console-subsystem executable opens a console that also ends the app on close.
        self.assertIn('#![cfg_attr(windows, windows_subsystem = "windows")]', main)

    def test_executable_embeds_the_icon_qt_loads_for_its_windows(self):
        build = (ROOT / "rust-core/desktop/app/build.rs").read_text(encoding="utf-8")
        # Qt's Windows platform plugin loads the window class icon by this name only.
        self.assertRegex(build, r'IDI_ICON1 ICON "\{icon\}"')
        self.assertIn('"packaging/windows/app_icon.ico"', build)
        self.assertIn("cargo:rustc-link-arg-bin=processlama=", build)
        # No header include: rc.exe must work without a developer environment.
        self.assertNotIn("#include", build[build.index("fn build_windows_resource"):])
        self.assertTrue((ROOT / "packaging/windows/app_icon.ico").read_bytes().startswith(b"\0\0\1\0"))

    def test_installer_shortcut_and_uninstall_entry_have_the_icon(self):
        wix = ET.fromstring((ROOT / "packaging/windows/processlama.wxs").read_bytes())
        icons = {icon.get("Id"): icon.get("SourceFile") for icon in wix.iter(f"{WIX}Icon")}
        self.assertEqual(1, len(icons))
        (icon_id, source), = icons.items()
        self.assertEqual("$(sys.SOURCEFILEDIR)app_icon.ico", source)
        shortcuts = list(wix.iter(f"{WIX}Shortcut"))
        self.assertTrue(shortcuts)
        for shortcut in shortcuts:
            # An advertised shortcut without an Icon shows a blank icon.
            self.assertEqual(icon_id, shortcut.get("Icon"), shortcut.get("Id"))
        arp = [p for p in wix.iter(f"{WIX}Property") if p.get("Id") == "ARPPRODUCTICON"]
        self.assertEqual([icon_id], [p.get("Value") for p in arp])


if __name__ == "__main__":
    unittest.main()
