"use client";

import type { ReactNode } from "react";

import { Row, Switch } from "@/components/phone/screen";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";

/** A row with a switch at its end. */
export function Toggle({
  label,
  description,
  checked,
  disabled,
  onChange,
}: {
  label: string;
  description?: ReactNode;
  checked: boolean;
  disabled?: boolean;
  onChange: (next: boolean) => void;
}) {
  return (
    <Row label={label} description={description}>
      <Switch
        checked={checked}
        onChange={onChange}
        label={label}
        disabled={disabled}
      />
    </Row>
  );
}

/** A row with a menu of choices at its end. */
export function Choice<Key extends string>({
  label,
  description,
  value,
  choices,
  onChange,
  missing = "",
}: {
  label: string;
  description?: ReactNode;
  value: string;
  choices: readonly { key: Key; label: string }[];
  onChange: (key: Key) => void;
  /** Shown when the value is not one of the choices. */
  missing?: string;
}) {
  const known = choices.some((choice) => choice.key === value);
  return (
    <Row label={label} description={description}>
      <Select
        value={known ? value : ""}
        onValueChange={(next) => {
          const choice = choices.find(({ key }) => key === next);
          if (choice) onChange(choice.key);
        }}
      >
        <SelectTrigger
          size="sm"
          aria-label={label}
          className="bg-raised hover:bg-raised-hover w-auto max-w-[62%] rounded-full pl-3.5"
        >
          <SelectValue placeholder={missing} />
        </SelectTrigger>
        <SelectContent align="end">
          {choices.map((choice) => (
            <SelectItem key={choice.key} value={choice.key}>
              {choice.label}
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
    </Row>
  );
}
