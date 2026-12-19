#!/usr/bin/env python3
"""Regenerates the data behind Settings > Advanced > Open-source libraries.

Run from anywhere:

    python android/tools/gen_libraries.py

It asks Gradle for the release runtime classpath of the app, the same graph as
`gradlew app:dependencies --configuration releaseRuntimeClasspath` (JAVA_HOME and
ANDROID_HOME must be set, as for a build), reads each component's licence from its POM,
and writes:

    app/src/main/assets/about/libraries.json      every shipped component
    app/src/main/assets/about/host_third_party.md copy of pc/THIRD_PARTY.md, when it exists
    app/src/main/assets/licenses/*.txt            each licence text, stored once

Gradle downloads any POM it has not cached from the project's own repositories. Nothing is
guessed: a component whose POM states no licence is written as "not stated". The build
files are not touched; the listing task comes from a temporary init script.
"""
import glob
import json
import os
import re
import subprocess
import sys
import tempfile
import xml.etree.ElementTree as ET

HERE = os.path.dirname(os.path.abspath(__file__))
ANDROID = os.path.dirname(HERE)
REPO = os.path.dirname(ANDROID)
ASSETS = os.path.join(ANDROID, "app", "src", "main", "assets")

APACHE = "Apache-2.0"
LICENCE_FILES = {APACHE: "licenses/Apache-2.0.txt"}


INIT_SCRIPT = """
allprojects {
    if (path == ':app') {
        tasks.register('udListLibraries') {
            doLast {
                def ids = configurations.releaseRuntimeClasspath.incoming.resolutionResult.allComponents
                    .collect { it.id }
                    .findAll { it instanceof org.gradle.api.artifacts.component.ModuleComponentIdentifier }
                // Module metadata carries no licence, so ask the repositories for each POM.
                def poms = configurations.detachedConfiguration(
                    ids.collect { dependencies.create("${it.group}:${it.module}:${it.version}@pom") } as Dependency[]
                )
                poms.transitive = false
                def files = [:]
                poms.resolvedConfiguration.lenientConfiguration.artifacts.each {
                    def m = it.moduleVersion.id
                    files["${m.group}:${m.name}:${m.version}"] = it.file.absolutePath
                }
                ids.each {
                    def key = "${it.group}:${it.module}:${it.version}"
                    println "UDLIB|${it.group}|${it.module}|${it.version}|${files[key] ?: ''}"
                }
            }
        }
    }
}
"""


def gradle_libraries():
    """[(group, artifact, version, pom path or "")] for the release runtime classpath."""
    wrapper = os.path.join(ANDROID, "gradlew.bat" if os.name == "nt" else "gradlew")
    with tempfile.TemporaryDirectory() as folder:
        init = os.path.join(folder, "ud-libraries.init.gradle")
        with open(init, "w", encoding="utf-8") as out:
            out.write(INIT_SCRIPT)
        text = subprocess.run(
            [wrapper, "-I", init, "app:udListLibraries", "--console=plain", "-q"],
            cwd=ANDROID, check=True, capture_output=True, text=True,
        ).stdout
    found = []
    for line in text.splitlines():
        if line.startswith("UDLIB|"):
            found.append(tuple(line.split("|")[1:5]))
    return sorted(set(found))


def strip_ns(tag):
    return tag.rsplit("}", 1)[-1]


def pom_info(path, depth=0):
    """(display name, [licence names]) from a POM; ("", []) if there is none."""
    if not path or not os.path.exists(path):
        return "", []
    try:
        root = ET.parse(path).getroot()
    except ET.ParseError:
        return "", []
    name = ""
    licences = []
    parent = {}
    for child in root:
        tag = strip_ns(child.tag)
        if tag == "name" and child.text:
            name = child.text.strip()
        elif tag == "licenses":
            for licence in child:
                for field in licence:
                    if strip_ns(field.tag) == "name" and field.text:
                        licences.append(field.text.strip())
        elif tag == "parent":
            parent = {strip_ns(field.tag): (field.text or "").strip() for field in child}
    if not licences and depth < 4:
        # Maven inherits <licenses> from the parent POM (ZXing states it only there).
        licences = pom_info(parent_pom(path, parent), depth + 1)[1]
    return name, licences


def parent_pom(path, parent):
    """The parent POM beside [path] in Gradle's module cache, or "" when it is not there."""
    if not all(parent.get(key) for key in ("groupId", "artifactId", "version")):
        return ""
    # <cache>/<group>/<artifact>/<version>/<hash>/<file>.pom
    cache = os.path.dirname(os.path.dirname(os.path.dirname(os.path.dirname(os.path.dirname(path)))))
    found = glob.glob(os.path.join(
        cache, parent["groupId"], parent["artifactId"], parent["version"], "*",
        f'{parent["artifactId"]}-{parent["version"]}.pom'))
    return sorted(found)[0] if found else ""


def licence_id(names):
    """Maps the POM's wording to a bundled text, only for wordings that are unambiguous."""
    for name in names:
        folded = name.lower()
        if "apache" in folded and "2.0" in folded:
            return APACHE
    return None


def apache_text():
    """The Apache License 2.0 as shipped with the Gradle distribution on this machine."""
    pattern = os.path.join(os.path.expanduser("~"), ".gradle", "wrapper", "dists", "*", "*", "*", "LICENSE")
    for path in sorted(glob.glob(pattern)):
        text = open(path, encoding="utf-8").read()
        end = text.find("END OF TERMS AND CONDITIONS")
        if "Apache License" in text[:200] and end > 0:
            return text[:end + len("END OF TERMS AND CONDITIONS")].strip("\n") + "\n"
    sys.exit("No Apache-2.0 text found in the Gradle distribution; run a build first.")


def artwork():
    """The table in docs/art/CREDITS.md, kept word for word."""
    path = os.path.join(REPO, "docs", "art", "CREDITS.md")
    works = []
    closing = ""
    for line in open(path, encoding="utf-8").read().splitlines():
        cells = [cell.strip() for cell in line.strip().strip("|").split("|")]
        if line.startswith("|") and len(cells) == 4 and cells[0].startswith("`"):
            works.append({"artist": cells[1], "title": cells[2], "date": cells[3]})
        elif line.startswith("All "):
            closing = line.strip()
    return works, closing


def app_version():
    gradle = open(os.path.join(ANDROID, "app", "build.gradle"), encoding="utf-8").read()
    match = re.search(r'versionName\s+"([^"]+)"', gradle)
    return match.group(1) if match else ""


def write(path, text):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w", encoding="utf-8", newline="\n") as out:
        out.write(text)


def main():
    libraries = []
    for group, artifact, version, pom in gradle_libraries():
        name, names = pom_info(pom)
        known = licence_id(names)
        libraries.append({
            "name": name or artifact,
            "id": f"{group}:{artifact}",
            "version": version,
            "license": ", ".join(dict.fromkeys(names)) or "not stated",
            "text": LICENCE_FILES.get(known, ""),
        })
    if not libraries:
        sys.exit("Gradle listed no dependencies; refusing to write an empty list.")

    write(os.path.join(ASSETS, "licenses", "Apache-2.0.txt"), apache_text())
    for source, target in [
        (os.path.join(REPO, "license.md"), "UberDisplay-MIT.txt"),
        (os.path.join(REPO, "docs", "fonts", "OFL-CormorantGaramond.txt"), "OFL-CormorantGaramond.txt"),
        (os.path.join(REPO, "docs", "fonts", "OFL-Inter.txt"), "OFL-Inter.txt"),
    ]:
        write(os.path.join(ASSETS, "licenses", target), open(source, encoding="utf-8").read())

    host = os.path.join(REPO, "pc", "THIRD_PARTY.md")
    host_asset = os.path.join(ASSETS, "about", "host_third_party.md")
    if os.path.exists(host):
        write(host_asset, open(host, encoding="utf-8").read())
    elif os.path.exists(host_asset):
        os.remove(host_asset)

    works, closing = artwork()
    data = {
        "generated_by": "android/tools/gen_libraries.py",
        "app": {"name": "UberDisplay", "version": app_version(), "license": "MIT License",
                "text": "licenses/UberDisplay-MIT.txt"},
        "libraries": libraries,
        "bundled": [
            {"name": "SonarPen SDK", "id": "libs/sonarpen-sdk/libs/sonarpen.aar", "version": "",
             "license": "licence not stated in the SDK", "text": ""},
            # Keyboard legends (assets/keyboard/layouts.txt), generated by gen_keyboard_layouts.py,
            # which also writes the two licence texts.
            {"name": "Unicode CLDR keyboard data", "id": "assets/keyboard/layouts.txt", "version": "43",
             "license": "Unicode License", "text": "licenses/Unicode-CLDR.txt"},
            {"name": "xkeyboard-config (Colemak, Colemak-DH, Workman and BEPO layouts)",
             "id": "assets/keyboard/layouts.txt", "version": "",
             "license": "MIT/X11-style licences", "text": "licenses/xkeyboard-config.txt"},
        ],
        "fonts": [
            {"name": "Cormorant Garamond", "id": "res/font/cormorant_garamond_vf.ttf", "version": "",
             "license": "SIL Open Font License 1.1", "text": "licenses/OFL-CormorantGaramond.txt"},
            {"name": "Inter", "id": "res/font/inter_vf.ttf", "version": "",
             "license": "SIL Open Font License 1.1", "text": "licenses/OFL-Inter.txt"},
        ],
        "artwork": {"note": closing, "works": works},
    }
    write(os.path.join(ASSETS, "about", "libraries.json"), json.dumps(data, indent=1, ensure_ascii=False) + "\n")
    stated = sum(1 for lib in libraries if lib["license"] != "not stated")
    print(f"{len(libraries)} libraries ({stated} with a stated licence), {len(works)} artworks, "
          f"host list {'included' if os.path.exists(host) else 'absent'}")


if __name__ == "__main__":
    main()
