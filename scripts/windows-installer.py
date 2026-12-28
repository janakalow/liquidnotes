#!/usr/bin/env python3
"""Describe the Windows installer, in the form that wixl reads.

    windows-installer.py FOLDER VERSION > LiquidNote.wxs

FOLDER holds the finished app. It installs for the person who runs it, so it
needs no administrator. A newer version takes the place of the old one. What
the app keeps in %APPDATA%\\LiquidNote is no part of the installer, so it
survives both a new version and removal.
"""
import pathlib
import sys
from xml.sax.saxutils import quoteattr

folder, version = pathlib.Path(sys.argv[1]), sys.argv[2]

# Never change these: Windows finds the version to replace by UPGRADE.
UPGRADE = "a4f0f9e6-5a39-4a0e-9c1b-6f2d1c7b8e53"
APP = "c0b2f2a7-8d5e-4c64-b1d1-3f0a5f1f7a21"
LICENSES = "5e1f6f0c-2f63-4b8a-9f0d-7f6f3f9f4c32"
MENU = "9b7d3c1e-64f2-4f0b-8a55-1d2e6c9a0b43"
TYPES = "e3a86d54-0c17-4d6f-a2be-8c4b7f5d2e64"


def files(where, keys):
    out = []
    for f in sorted(p for p in where.iterdir() if p.is_file()):
        key = keys.get(f.name, "L_" + "".join(c if c.isalnum() else "_" for c in f.name))
        out.append(f'<File Id="{key}" Name={quoteattr(f.name)} Source={quoteattr(str(f))} />')
    return "\n            ".join(out)


def mark(name):
    """What tells Windows that a part is installed for this person."""
    return (
        f'<RegistryValue Root="HKCU" Key="Software\\LiquidNote" Name="{name}" '
        'Type="integer" Value="1" KeyPath="yes" />'
    )


def value(key, text):
    key = "Software\\Classes\\" + key
    return f'<RegistryValue Root="HKCU" Key="{key}" Type="string" Value={quoteattr(text)} />'


app = files(folder, {"LiquidNote.exe": "Program", "pdfium.dll": "Pdfium"})
print(f"""<?xml version="1.0" encoding="utf-8"?>
<Wix xmlns="http://schemas.microsoft.com/wix/2006/wi">
  <Product Id="*" Name="LiquidNote" Language="1033" Version="{version}"
      Manufacturer="LiquidNote" UpgradeCode="{UPGRADE}">
    <Package InstallerVersion="500" Compressed="yes" InstallScope="perUser"
        Description="LiquidNote {version}" Manufacturer="LiquidNote" />
    <MajorUpgrade DowngradeErrorMessage="A newer version of LiquidNote is already installed." />
    <Media Id="1" Cabinet="app.cab" EmbedCab="yes" />
    <Icon Id="LiquidNote.ico" SourceFile="crates/app/assets/icon.ico" />
    <Property Id="ARPPRODUCTICON" Value="LiquidNote.ico" />
    <Property Id="ARPNOMODIFY" Value="1" />
    <!-- Always put this version's files in place, whatever is there. -->
    <Property Id="REINSTALLMODE" Value="amus" />

    <Directory Id="TARGETDIR" Name="SourceDir">
      <Directory Id="LocalAppDataFolder">
        <Directory Id="Programs" Name="Programs">
          <Directory Id="INSTALLDIR" Name="LiquidNote">
            <Component Id="App" Guid="{APP}">
            {mark("app")}
            {app}
            <RemoveFolder Id="RemoveApp" On="uninstall" />
            </Component>
            <Component Id="Types" Guid="{TYPES}">
            {mark("types")}
            {value(".lnproj", "LiquidNote.Project")}
            {value(".liquidnote", "LiquidNote.Project")}
            {value("LiquidNote.Project", "LiquidNote project")}
            {value("LiquidNote.Project\\DefaultIcon", "[INSTALLDIR]LiquidNote.exe,0")}
            {value("LiquidNote.Project\\shell\\open\\command", '"[INSTALLDIR]LiquidNote.exe" "%1"')}
            </Component>
            <Directory Id="Licenses" Name="licenses">
              <Component Id="Licences" Guid="{LICENSES}">
              {mark("licenses")}
              {files(folder / "licenses", {})}
              <RemoveFolder Id="RemoveLicenses" On="uninstall" />
              </Component>
            </Directory>
          </Directory>
        </Directory>
      </Directory>
      <Directory Id="ProgramMenuFolder">
        <Component Id="Menu" Guid="{MENU}">
          {mark("menu")}
          <Shortcut Id="MenuEntry" Name="LiquidNote" Description="Read PDFs and gather notes"
              Target="[INSTALLDIR]LiquidNote.exe" WorkingDirectory="INSTALLDIR"
              Icon="LiquidNote.ico" />
        </Component>
      </Directory>
    </Directory>

    <Feature Id="Everything" Title="LiquidNote" Level="1">
      <ComponentRef Id="App" />
      <ComponentRef Id="Types" />
      <ComponentRef Id="Licences" />
      <ComponentRef Id="Menu" />
    </Feature>

    <!-- The installer has no pages of its own, so the app opens to show that
         it is done. Not when it runs unseen, as from a company's own tools. -->
    <CustomAction Id="OpenApp" FileKey="Program" ExeCommand="" Return="asyncNoWait" />
    <InstallExecuteSequence>
      <Custom Action="OpenApp" After="InstallFinalize">NOT REMOVE AND UILevel &gt; 2</Custom>
    </InstallExecuteSequence>
  </Product>
</Wix>""")
