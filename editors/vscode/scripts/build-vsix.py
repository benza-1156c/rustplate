#!/usr/bin/env python3
"""Build the extension's .vsix without vsce.

`vsce` needs npm just to start, which this machine does not have, so this
script writes the same archive by hand: a ZIP with the VSIX manifest, the content types
and the extension files under `extension/`.

    python3 editors/vscode/scripts/build-vsix.py
    codium --install-extension editors/vscode/rustplate-<version>.vsix

Everything is read from `package.json`, so bumping the version there is enough.
"""

import json
import os
import zipfile

EXTENSION_ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
INCLUDED = ["package.json", "extension.js", "language-configuration.json", "README.md"]
INCLUDED_DIRECTORIES = ["src", "syntaxes", "examples", "node_modules"]

CONTENT_TYPES = """<?xml version="1.0" encoding="utf-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension=".json" ContentType="application/json"/>
  <Default Extension=".js" ContentType="application/javascript"/>
  <Default Extension=".md" ContentType="text/markdown"/>
  <Default Extension=".vsixmanifest" ContentType="text/xml"/>
</Types>
"""

MANIFEST = """<?xml version="1.0" encoding="utf-8"?>
<PackageManifest Version="2.0.0" xmlns="http://schemas.microsoft.com/developer/vsx-schema/2011" xmlns:d="http://schemas.microsoft.com/developer/vsx-schema-design/2011">
  <Metadata>
    <Identity Language="en-US" Id="{name}" Version="{version}" Publisher="{publisher}" />
    <DisplayName>{display}</DisplayName>
    <Description xml:space="preserve">{description}</Description>
    <Tags>template,html,rhai,rustplate</Tags>
    <Categories>Programming Languages</Categories>
    <Properties>
      <Property Id="Microsoft.VisualStudio.Code.Engine" Value="{engine}" />
      <Property Id="Microsoft.VisualStudio.Code.ExtensionDependencies" Value="" />
      <Property Id="Microsoft.VisualStudio.Code.ExtensionPack" Value="" />
      <Property Id="Microsoft.VisualStudio.Code.ExtensionKind" Value="workspace" />
      <Property Id="Microsoft.VisualStudio.Code.LocalizedLanguages" Value="" />
    </Properties>
  </Metadata>
  <Installation>
    <InstallationTarget Id="Microsoft.VisualStudio.Code" />
    <InstallationTarget Id="Microsoft.VisualStudio.Code.OSS" />
  </Installation>
  <Dependencies/>
  <Assets>
    <Asset Type="Microsoft.VisualStudio.Code.Manifest" Path="extension/package.json" Addressable="true" />
    <Asset Type="Microsoft.VisualStudio.Code.Readme" Path="extension/README.md" Addressable="true" />
  </Assets>
</PackageManifest>
"""


def extension_files():
    files = list(INCLUDED)
    for directory in INCLUDED_DIRECTORIES:
        root = os.path.join(EXTENSION_ROOT, directory)
        if not os.path.isdir(root):
            # `node_modules` exists only after `bun install` (the extension's
            # one dependency, vscode-html-languageservice). Without it the
            # archive is still buildable; src/htmlData.js then offers no
            # attribute completions instead of failing.
            continue
        for current, _, names in os.walk(root):
            if directory == "node_modules" and os.path.relpath(current, root).split(os.sep)[0] == ".bin":
                continue
            for name in sorted(names):
                files.append(os.path.relpath(os.path.join(current, name), EXTENSION_ROOT))
    return files


def main():
    with open(os.path.join(EXTENSION_ROOT, "package.json"), encoding="utf-8") as handle:
        package = json.load(handle)

    manifest = MANIFEST.format(
        name=package["name"],
        version=package["version"],
        publisher=package["publisher"],
        display=package["displayName"],
        description=package["description"],
        engine=package["engines"]["vscode"],
    )

    output = os.path.join(EXTENSION_ROOT, "rustplate-{}.vsix".format(package["version"]))
    with zipfile.ZipFile(output, "w", zipfile.ZIP_DEFLATED) as archive:
        archive.writestr("[Content_Types].xml", CONTENT_TYPES)
        archive.writestr("extension.vsixmanifest", manifest)
        for path in extension_files():
            archive.write(
                os.path.join(EXTENSION_ROOT, path),
                "extension/" + path.replace(os.sep, "/"),
            )

    print("wrote {} ({} bytes)".format(output, os.path.getsize(output)))


if __name__ == "__main__":
    main()
