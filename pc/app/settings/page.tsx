"use client";

// Settings: appearance, profiles and behaviour defaults.

import Link from "next/link";
import { useState } from "react";
import { useToast } from "../components/Toast";
import { Card, Field, PageHeader } from "../components/ui";
import { invoke } from "../lib/tauri";
import { useTheme, type ThemeChoice } from "../lib/theme";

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
          subtitle="Key behaviour. Kept for this window only; the host does not save them yet."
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
