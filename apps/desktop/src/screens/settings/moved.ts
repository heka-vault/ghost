/**
 * Every control Settings had before ADR 0073 (2026-11-14, eleven pages) and where it lives
 * now, with General's trim after the flow review the same day (about ten controls). Pure data: test/settings-structure.test.ts resolves each new address to a route, and
 * the PR’s checklist is this list.
 */
export interface Moved {
  /** The page it was on. */
  was: string;
  control: string;
  /** Its address now. */
  now: string;
  /** Where that is, in words. */
  where: string;
}

const m = (was: string, control: string, now: string, where: string): Moved => ({ was, control, now, where });

export const MOVED: Moved[] = [
  // General
  m("General", "Finish setup (while unfinished)", "/settings/general", "General"),
  m("General", "Set up Ghost (the first run again)", "/settings/developer/tests", "Developer › Tests › Replay the first run; General’s “Finish setting up Ghost” while a step was skipped"),
  m("General", "Float over the desktop", "/settings/general/floating", "General › Where Ghost appears"),
  m("General", "Ghost appears on (monitor)", "/settings/general/floating", "General › Where Ghost appears › Floating options…"),
  m("General", "Where on the screen", "/settings/general/floating", "General › Where Ghost appears › Floating options…"),
  m("General", "Captions", "/settings/general/floating", "General › Where Ghost appears › Floating options…"),
  m("General", "While my screen is shared", "/settings/general/floating", "General › Where Ghost appears › Floating options…"),
  m("General", "Version, build, desktop app", "/settings/about", "About"),
  m("General", "Settings file", "/settings/developer/advanced", "Developer › Advanced pages"),
  m("General", "Updates: check now, check for updates, update and restart, what’s new", "/settings/about/updates", "About › Updates"),
  m("General", "Error reports: send", "/settings/general/reports", "General"),
  m("General", "Error reports: the last 20 as sent", "/settings/about/sent", "About, beside the diagnostic report"),
  m("General", "Remove Ghost from this computer (six kinds, Show, Remove and quit)", "/settings/general/remove", "Its own page, from General’s one row"),
  m("General", "Apps (how many are connected)", "/apps", "The rail’s Apps"),
  // Model
  m("Model", "Every control of the model connection, its Test and its key", "/settings/model", "Model"),
  m("Agents", "Old agent bookmarks", "/", "Ghost"),
  // Passwords
  m("Passwords", "Every password by name, what uses it, last used", "/settings/developer/passwords", "Developer › Passwords"),
  m("Passwords", "Add, replace or delete a password", "/settings/developer/passwords", "Developer › Passwords, and where each is used"),
  m("Passwords", "Unlock the keyring, import plain files", "/settings/developer/passwords", "Developer › Passwords (the locked-keyring note leads there)"),
  m("Passwords", "The model’s key", "/settings/model", "Model, in place"),
  m("Passwords", "The realtime voice’s key", "/settings/sound/voice-mode", "Sound › Voice mode, in place"),
  m("Passwords", "An app’s key", "/apps/github", "The app’s page, in place"),
  // Skills
  m("Skills", "Every skill, add, remove, the catalog", "/settings/developer/skills", "Developer › Skills"),
  m("Permissions", "Old permission bookmarks", "/settings/general", "General"),
  // Sound
  m("Sound", "Voice, wake phrases, sensitivity, wake takes", "/settings/sound/voice", "Sound"),
  m("Sound", "Listening, microphone, wake microphone, repair, speakers, echo cancellation", "/settings/sound/audio", "Sound"),
  m("Sound", "Voice mode (realtime), while Ghost speaks, voice models", "/settings/sound", "Sound"),
  // Phone
  m("Phone", "Old phone bookmarks", "/settings/general", "General"),
  // Outside tools
  m("Outside tools", "Add or remove a client, its token, the listener", "/settings/developer/tools", "Developer › Outside tools"),
  // Notifications
  m("Notifications", "Ghost asks at the desk, desktop notification", "/settings/general/reach", "General › How Ghost reaches you"),
  m("Notifications", "How long before the next way, quiet hours, what is carried, the greeting, urgency, ntfy, SMS, WhatsApp", "/settings/developer/notifications", "Developer › Notification routes (linked from General)"),
  // Audit log
  m("Audit log", "Every change and its outcome, filters", "/settings/developer/audit", "Developer › Audit log"),
  // The tray, until now its only place
  m("Tray", "Start at login", "/settings/general/login", "General, and the tray"),
];

/** The pages a newcomer sees, before and after. */
export const PAGES_BEFORE = ["General", "Model", "Agents", "Passwords", "Skills", "Permissions", "Sound", "Phone", "Outside tools", "Notifications", "Audit log"];
export const PAGES_AFTER = ["General", "Model", "Sound", "About"];
