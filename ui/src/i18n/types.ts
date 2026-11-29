import type { en } from "./en";

/** `T` with every string literal widened to `string`, so another language can fill the shape. */
type Widen<T> = T extends string
  ? string
  : T extends (...args: infer A) => infer R
    ? (...args: A) => Widen<R>
    : T extends object
      ? { readonly [K in keyof T]: Widen<T[K]> }
      : T;

/**
 * The shape of a translation table: the English table's keys and function signatures. A table
 * with a missing or extra key does not type-check.
 */
export type Translations = Widen<typeof en>;
