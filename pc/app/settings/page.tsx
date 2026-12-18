"use client";

// Settings: appearance, profiles and behaviour defaults.

import Link from "next/link";
import { useEffect, useState } from "react";
import { useToast } from "../components/Toast";
import { Card, Check, Field, FieldGroup, PageHeader } from "../components/ui";
import { useHost } from "../lib/host";
import { describeError, invoke } from "../lib/tauri";
import { useTheme, type ThemeChoice } from "../lib/theme";
import { fallbackUsbModes, type UsbSettings } from "../lib/types";

/** The name and id this PC shows to devices (`get_host_identity` / `set_host_name`). */
function HostIdentityCard() {
  const toast = useToast();
  const [identity, setIdentity] = useState<{ hostId: string; name: string } | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [name, setName] = useState("");
  const [busy, setBusy] = useState(false);

  const load = () =>
    invoke<{ hostId: string; name: string }>("get_host_identity")
      .then((value) => {
        if (value) {
          setIdentity(value);
          setName(value.name);
          setError(null);
        }
      })
      .catch((err) => setError(describeError(err, "The host name could not be read.")));

  useEffect(() => {
    load();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const save = async (event: React.FormEvent) => {
    event.preventDefault();
    if (busy) {
      return;
    }
    setBusy(true);
    try {
      const saved = await invoke<{ hostId: string; name: string }>("set_host_name", { name });
      if (saved) {
        setIdentity(saved);
        setName(saved.name);
      }
      toast("Host name saved. Connected devices that support it are told the new name.", "success");
    } catch (err) {
      // The previous name stays in effect.
      setName(identity?.name ?? "");
      toast(describeError(err, "The host name was not saved. The previous name is still in effect."), "error");
    } finally {
      setBusy(false);
    }
  };

  return (
    <Card className="span-12 wide-4" title="This PC" subtitle="The name devices show for this host">
      <form className="stack" onSubmit={save}>
        <label className="field">
          <span className="field-label">Host name</span>
          <input
            className="input"
            value={name}
            maxLength={96}
            disabled={busy || !identity}
            onChange={(event) => setName(event.target.value)}
          />
          <span className="field-hint">
            Sent to a device each time it connects, over USB or the network. Leave empty to use the computer name.
          </span>
        </label>
        <div className="actions">
          <button className="button small" type="submit" disabled={busy || !identity || name === identity.name}>
            Save name
          </button>
        </div>
      </form>
      {identity && <p className="note">Host ID: {identity.hostId}</p>}
      {error && (
        <p className="note error">
          {error}{" "}
          <button className="button small quiet" type="button" onClick={load}>
            Retry
          </button>
        </p>
      )}
    </Card>
  );
}

/** The host's USB settings (`get_usb_settings` / `set_usb_settings`), saved on change. */
function UsbCard() {
  const toast = useToast();
  const { available, refreshAvailable } = useHost();
  const [settings, setSettings] = useState<UsbSettings | null>(null);
  const [busy, setBusy] = useState(false);
  const modes = available?.usb.modes ?? fallbackUsbModes;

  useEffect(() => {
    let cancelled = false;
    invoke<UsbSettings>("get_usb_settings")
      .then((value) => !cancelled && setSettings(value))
      .catch(() => !cancelled && setSettings(null));
    return () => {
      cancelled = true;
    };
  }, []);

  const save = async (next: UsbSettings) => {
    const before = settings;
    setSettings(next);
    setBusy(true);
    try {
      setSettings(await invoke<UsbSettings>("set_usb_settings", { settings: next }));
      refreshAvailable();
    } catch (err) {
      setSettings(before);
      toast(describeError(err, "Unable to save the USB settings."), "error");
    } finally {
      setBusy(false);
    }
  };

  const adb = available?.usb.adb;
  return (
    <Card
      className="span-12 wide-4"
      title="USB"
      subtitle={
        settings
          ? "Saved on this PC. Devices on USB are detected automatically and listed on the Devices view."
          : "Needs the host backend."
      }
    >
      {settings && (
        <div className="form-grid">
          <FieldGroup
            label="When a device is plugged in"
            wide
            hint="A device connects once it is unlocked, has allowed USB debugging and has UberDisplay open. Devices this PC has not seen before are added and connected only when the second option is on."
          >
            <Check
              label="Connect saved devices that are set to connect automatically"
              checked={settings.autoConnect}
              disabled={busy}
              onChange={(checked) => save({ ...settings, autoConnect: checked })}
            />
            <Check
              label="Also add and connect devices this PC has not seen before"
              checked={settings.autoConnectNew}
              disabled={busy}
              onChange={(checked) => save({ ...settings, autoConnectNew: checked })}
            />
          </FieldGroup>
          <Field
            label="Default USB mode"
            hint={`${modes.find((mode) => mode.mode === settings.defaultMode)?.note ?? ""} Each device can choose its own mode on the Devices view.`}
          >
            <select
              className="input"
              value={settings.defaultMode}
              disabled={busy}
              onChange={(event) => save({ ...settings, defaultMode: event.target.value === "accessory" ? "accessory" : "adb" })}
            >
              {modes.map((mode) => (
                <option key={mode.mode} value={mode.mode} disabled={!mode.available && settings.defaultMode !== mode.mode}>
                  {mode.label}
                  {mode.available ? "" : " (not available in this build)"}
                </option>
              ))}
            </select>
          </Field>
        </div>
      )}
      {adb && adb.state !== "ok" && adb.message && <p className="note error">{adb.message}</p>}
      {adb?.state === "ok" && <p className="note">adb in use: {adb.path}</p>}
    </Card>
  );
}

const THEMES: Array<[ThemeChoice, string]> = [
  ["system", "System"],
  ["dark", "Dark"],
  ["light", "Light"],
];

export default function SettingsPage() {
  const toast = useToast();
  const [theme, setTheme] = useTheme();
  const [profiles, setProfiles] = useState([
    { id: "studio", name: "Studio", description: "High fidelity for pen work", active: true, editing: false },
    { id: "mobile", name: "Mobile", description: "Balanced for quick sharing", active: false, editing: false },
  ]);
  const [defaultsConfig, setDefaultsConfig] = useState({
    palmRejection: true,
    pressureSmoothing: "Medium",
    autoReconnect: true,
    usbPriority: "Prefer USB",
  });

  const handleManagePresets = async () => {
    try {
      await invoke("record_action", { message: "Manage profiles opened" });
      toast("Profiles manager requested.", "success");
    } catch (err) {
      toast("Unable to open profiles.", "error");
      console.error(err);
    }
  };

  const handleActivateProfile = async (profile: string) => {
    try {
      await invoke("record_action", { message: `Activated profile ${profile}` });
      setProfiles((prev) =>
        prev.map((item) => ({
          ...item,
          active: item.name === profile,
        }))
      );
      toast(`Profile ${profile} activated.`, "success");
    } catch (err) {
      toast("Unable to activate profile.", "error");
      console.error(err);
    }
  };

  const handleEditProfile = (id: string) => {
    setProfiles((prev) =>
      prev.map((profile) => (profile.id === id ? { ...profile, editing: !profile.editing } : profile))
    );
  };

  const handleProfileChange = (id: string, key: "name" | "description", value: string) => {
    setProfiles((prev) => prev.map((profile) => (profile.id === id ? { ...profile, [key]: value } : profile)));
  };

  const handleSaveProfiles = async () => {
    try {
      await invoke("record_action", { message: "Profiles updated (local only)" });
      setProfiles((prev) => prev.map((profile) => ({ ...profile, editing: false })));
      toast("Profiles updated.", "success");
    } catch (err) {
      toast("Unable to save profiles.", "error");
      console.error(err);
    }
  };

  const handleDefaultsSave = async () => {
    try {
      await invoke("record_action", { message: "Defaults updated (local only)" });
      toast("Defaults updated.", "success");
    } catch (err) {
      toast("Unable to update defaults.", "error");
      console.error(err);
    }
  };

  return (
    <>
      <PageHeader
        eyebrow="Settings"
        title="Host preferences"
        lede={
          <>
            How this window looks and how the host behaves. Stream settings are under{" "}
            <Link href="/display">Display &amp; codec</Link>; licences and libraries are under{" "}
            <Link href="/about">About</Link>.
          </>
        }
      />

      <div className="grid">
        <HostIdentityCard />

        <Card className="span-12 wide-4" title="Appearance" subtitle="Saved on this PC">
          <fieldset className="field">
            <legend>Theme</legend>
            <div className="segmented">
              {THEMES.map(([value, label]) => (
                <label key={value}>
                  <input
                    type="radio"
                    name="theme"
                    value={value}
                    checked={theme === value}
                    onChange={() => setTheme(value)}
                  />
                  {label}
                </label>
              ))}
            </div>
            <span className="field-hint">System follows the operating system and changes with it.</span>
          </fieldset>
        </Card>

        <UsbCard />

        <Card
          className="span-7 wide-4"
          title="Profiles"
          subtitle="Stored configuration sets. Kept for this window only; the host does not save them yet."
        >
          <ul className="rows">
            {profiles.map((profile) => (
              <li key={profile.id}>
                <div className="row-main">
                  {profile.editing ? (
                    <>
                      <input
                        className="input"
                        aria-label="Profile name"
                        value={profile.name}
                        onChange={(event) => handleProfileChange(profile.id, "name", event.target.value)}
                      />
                      <input
                        className="input"
                        aria-label="Profile description"
                        value={profile.description}
                        onChange={(event) => handleProfileChange(profile.id, "description", event.target.value)}
                      />
                    </>
                  ) : (
                    <>
                      <span className="row-title">{profile.name}</span>
                      <span className="row-meta">{profile.description}</span>
                    </>
                  )}
                </div>
                <div className="actions">
                  <button
                    className="button small"
                    type="button"
                    aria-pressed={profile.active}
                    onClick={() => handleActivateProfile(profile.name)}
                  >
                    {profile.active ? "Active" : "Activate"}
                  </button>
                  <button className="button small quiet" type="button" onClick={() => handleEditProfile(profile.id)}>
                    {profile.editing ? "Cancel" : "Edit"}
                  </button>
                </div>
              </li>
            ))}
          </ul>
          <div className="actions">
            <button className="button" type="button" onClick={handleSaveProfiles}>
              Save profiles
            </button>
            <button className="button quiet" type="button" onClick={handleManagePresets}>
              Manage profiles
            </button>
          </div>
        </Card>

        <Card
          className="span-5 wide-4"
          title="Defaults"
          subtitle="Input and connection defaults. Kept for this window only; the host does not save them yet."
        >
          <div className="form-grid">
            <Field label="Palm rejection">
              <select
                className="input"
                value={defaultsConfig.palmRejection ? "on" : "off"}
                onChange={(event) => setDefaultsConfig({ ...defaultsConfig, palmRejection: event.target.value === "on" })}
              >
                <option value="on">On</option>
                <option value="off">Off</option>
              </select>
            </Field>
            <Field label="Pressure smoothing">
              <select
                className="input"
                value={defaultsConfig.pressureSmoothing}
                onChange={(event) => setDefaultsConfig({ ...defaultsConfig, pressureSmoothing: event.target.value })}
              >
                <option value="Low">Low</option>
                <option value="Medium">Medium</option>
                <option value="High">High</option>
              </select>
            </Field>
            <Field label="Auto reconnect">
              <select
                className="input"
                value={defaultsConfig.autoReconnect ? "on" : "off"}
                onChange={(event) => setDefaultsConfig({ ...defaultsConfig, autoReconnect: event.target.value === "on" })}
              >
                <option value="on">On</option>
                <option value="off">Off</option>
              </select>
            </Field>
            <Field label="USB priority">
              <select
                className="input"
                value={defaultsConfig.usbPriority}
                onChange={(event) => setDefaultsConfig({ ...defaultsConfig, usbPriority: event.target.value })}
              >
                <option value="Prefer USB">Prefer USB</option>
                <option value="Prefer Wi-Fi">Prefer Wi-Fi</option>
                <option value="Balanced">Balanced</option>
              </select>
            </Field>
          </div>
          <div className="actions">
            <button className="button" type="button" onClick={handleDefaultsSave}>
              Save defaults
            </button>
          </div>
        </Card>
      </div>
    </>
  );
}
