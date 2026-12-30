/** Small pieces both views of the *Auto* tab use. */
import { type ReactNode, useId } from "react";

import { NativeSelect } from "@/components/ui/native-select";

/** What the view does, before there is a result; `children` is its button. */
export function Intro({ icon, text, children }: { icon: ReactNode; text: string; children?: ReactNode }) {
  return (
    <div className="flex flex-1 flex-col items-center justify-center gap-2 p-6 text-center text-muted-foreground">
      {icon}
      <p className="text-xs">{text}</p>
      {children}
    </div>
  );
}

export function Hint({ children, testId }: { children: ReactNode; testId?: string }) {
  return (
    <p className="text-xs text-muted-foreground" data-testid={testId}>
      {children}
    </p>
  );
}

/** A labelled native select on one row. */
export function SelectField<T extends string>({
  label,
  value,
  options,
  disabled,
  testId,
  onChange,
}: {
  label: string;
  value: T;
  options: readonly { value: T; label: string }[];
  disabled?: boolean;
  testId: string;
  onChange: (value: T) => void;
}) {
  const id = useId();
  return (
    <div className="flex min-w-0 items-center gap-2 text-xs">
      <label htmlFor={id} className="w-20 shrink-0 text-muted-foreground">
        {label}
      </label>
      <NativeSelect
        id={id}
        className="h-7 min-w-0 flex-1 truncate px-2 text-xs"
        title={options.find((option) => option.value === value)?.label}
        value={value}
        disabled={disabled}
        data-testid={testId}
        onChange={(event) => {
          const picked = options.find((option) => option.value === event.target.value);
          if (picked) onChange(picked.value);
        }}
      >
        {options.map((option) => (
          <option key={option.value} value={option.value}>
            {option.label}
          </option>
        ))}
      </NativeSelect>
    </div>
  );
}
