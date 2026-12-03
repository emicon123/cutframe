import { useId, useState } from "react";

import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { NativeSelect } from "@/components/ui/native-select";
import { t } from "@/i18n";

import { Field } from "./Field";
import { type ExportPresetId, isUserPresetKey, PRESET_IDS, type PresetValue } from "./presets";
import { applyPreset, applyUserPreset, type ExportForm, parseMbps } from "./settings";
import {
  deleteUserPreset,
  findPresetByName,
  normalizePresetName,
  saveUserPreset,
  type UserPreset,
  userPresetKey,
} from "./userPresets";

type Props = {
  form: ExportForm;
  /** What the select shows (`presetLabel`). */
  label: PresetValue;
  presets: readonly UserPreset[];
  onPresetsChange: (presets: UserPreset[]) => void;
  onFormChange: (update: (form: ExportForm) => ExportForm) => void;
  /** Custom was picked: show the custom settings. */
  onCustom: () => void;
};

/** The name being typed for *Save as preset…*; `replace` once the user was asked about a same name. */
type Saving = { name: string; replace: boolean; invalid: boolean };

/**
 * The preset select (built-in presets, the user's saved ones, Custom) with *Save as preset…* and,
 * for a saved preset, *Delete preset* (F2.101, export-extended.md §2).
 */
export function PresetField({ form, label, presets, onPresetsChange, onFormChange, onCustom }: Props) {
  const ids = { select: useId(), name: useId() };
  const [saving, setSaving] = useState<Saving | null>(null);
  const selectedUser = isUserPresetKey(label) ? presets.find((p) => userPresetKey(p) === label) : undefined;
  const bitrateUnreadable = form.video.quality === "custom" && parseMbps(form.customMbps) === null;

  const save = () => {
    if (saving === null) return;
    const name = normalizePresetName(saving.name);
    if (name === null || bitrateUnreadable) {
      setSaving({ ...saving, invalid: true });
      return;
    }
    const existing = findPresetByName(presets, name);
    if (existing && !saving.replace) {
      setSaving({ ...saving, replace: true, invalid: false });
      return;
    }
    const result = saveUserPreset(name, form.video, form.customMbps);
    onPresetsChange(result.presets);
    onFormChange((f) => applyUserPreset(f, result.saved));
    setSaving(null);
  };

  const existing = saving ? findPresetByName(presets, saving.name) : undefined;

  return (
    <div className="grid gap-2">
      <Field label={t.export.preset} htmlFor={ids.select}>
        <div className="flex gap-2">
          <NativeSelect
            id={ids.select}
            data-testid="export-preset"
            value={label}
            onChange={(e) => {
              const value = e.target.value;
              if (value === "custom") {
                onCustom();
              } else if (isUserPresetKey(value)) {
                const preset = presets.find((p) => userPresetKey(p) === value);
                if (preset) onFormChange((f) => applyUserPreset(f, preset));
              } else {
                onFormChange((f) => applyPreset(f, value as ExportPresetId));
              }
            }}
          >
            {PRESET_IDS.map((id) => (
              <option key={id} value={id}>
                {t.export.presets[id]}
              </option>
            ))}
            {presets.length > 0 && (
              <optgroup label={t.export.userPresets}>
                {presets.map((preset) => (
                  <option key={preset.id} value={userPresetKey(preset)}>
                    {preset.name}
                  </option>
                ))}
              </optgroup>
            )}
            <option value="custom">{t.export.presets.custom}</option>
          </NativeSelect>
          {selectedUser && (
            <Button
              type="button"
              variant="outline"
              aria-label={t.export.deletePresetLabel(selectedUser.name)}
              onClick={() => onPresetsChange(deleteUserPreset(selectedUser.id))}
            >
              {t.export.deletePreset}
            </Button>
          )}
          {saving === null && (
            <Button
              type="button"
              variant="outline"
              onClick={() => setSaving({ name: selectedUser?.name ?? "", replace: false, invalid: false })}
            >
              {t.export.savePreset}
            </Button>
          )}
        </div>
      </Field>
      {saving !== null && (
        <div className="grid gap-1.5">
          <label htmlFor={ids.name} className="text-xs text-muted-foreground">
            {t.export.presetName}
          </label>
          <div className="flex gap-2">
            <Input
              id={ids.name}
              value={saving.name}
              placeholder={t.export.presetNamePlaceholder}
              spellCheck={false}
              autoFocus
              aria-invalid={saving.invalid || undefined}
              onChange={(e) => setSaving({ name: e.target.value, replace: false, invalid: false })}
              onKeyDown={(e) => {
                // Enter saves the preset instead of submitting the export form.
                if (e.key === "Enter") {
                  e.preventDefault();
                  save();
                }
              }}
            />
            <Button type="button" variant="ghost" onClick={() => setSaving(null)}>
              {t.export.cancelSavePreset}
            </Button>
            <Button type="button" variant={saving.replace ? "destructive" : "default"} onClick={save}>
              {saving.replace ? t.export.replacePreset : t.export.savePresetConfirm}
            </Button>
          </div>
          {saving.invalid && (
            <p role="alert" className="text-xs text-destructive">
              {bitrateUnreadable ? t.export.formErrors.bitrate : t.export.presetNameInvalid}
            </p>
          )}
          {saving.replace && existing && (
            <p role="alert" className="text-xs">
              {t.export.replacePresetQuestion(existing.name)}
            </p>
          )}
        </div>
      )}
    </div>
  );
}
