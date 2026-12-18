/** Shared pieces for Ghost's dictation UI and floating bubble. */
export { useGhost, GhostProvider } from "./ghost";
export type { GhostState } from "./ghost";
export { phaseOf, phaseText, relativeTime, formatTime, formatDateTime, errorText, buildText, versionLine } from "./format";
export type { GhostPhase, Tone } from "./format";
export { createDictationLive } from "./dictationLive";
export type { DictationLive } from "./dictationLive";
export { GHOST_PATH, GHOST_PATH_SMALL, lineHue } from "./brand";
export { createMotion, detailFor, stillPose, LOOK_AT_YOU } from "./mascot";
export type { Attrs as MascotAttrs, Character, Ctx as MascotCtx, Detail as MascotDetail, El as MascotEl, Frame as MascotFrame, Look, Mood as MascotMood, Motion as MascotMotion, Scene as MascotScene } from "./mascot";
export { WISP, wavePose, wispGlyph } from "./wisp";
export { EYES as WISP_EYES, HEM, MITTS_FROM, SMALL_EYES_UNDER, WISP_BOX, hemCurves, hemPath, mittPaths, mittPlaces, wispPath } from "./figure";
export type { Cubic, Eye } from "./figure";
export { ARCS, EYE_INK, INK, MARK_STATES, NIGHT, OFF_RED, adaptiveSvg, desktopIconFiles, figurePaths, ladder, markSvg, monoSvg, notificationSvg, notificationVector, offStrike, REACH_PLACES, reachCardSvg, trayIconFiles, traySvg, wordmarkSvg } from "./mark";
export type { Ladder, MarkFile, MarkOptions, MarkState, ReachPlace, RingMode } from "./mark";
