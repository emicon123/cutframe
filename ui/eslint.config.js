import js from "@eslint/js";
import reactHooks from "eslint-plugin-react-hooks";
import globals from "globals";
import tseslint from "typescript-eslint";

export default tseslint.config(
  { ignores: ["dist", "coverage", "src/bindings.ts", "src/components/ui"] },
  {
    files: ["**/*.{ts,tsx}"],
    extends: [
      js.configs.recommended,
      ...tseslint.configs.strictTypeChecked,
      reactHooks.configs.flat.recommended,
    ],
    languageOptions: {
      globals: globals.browser,
      parserOptions: { projectService: true, tsconfigRootDir: import.meta.dirname },
    },
    rules: {
      "@typescript-eslint/restrict-template-expressions": ["error", { allowNumber: true }],
      "@typescript-eslint/no-confusing-void-expression": ["error", { ignoreArrowShorthand: true }],
      // Native dialogs go through `src/lib/dialogs.ts`, so e2e builds can answer them (task 0490).
      "no-restricted-imports": [
        "error",
        {
          paths: [
            { name: "@tauri-apps/plugin-dialog", message: "Use the wrappers in @/lib/dialogs instead." },
          ],
        },
      ],
    },
  },
  {
    // The wrapper itself, and tests that mock the plugin underneath it.
    files: ["src/lib/dialogs.ts", "**/*.test.{ts,tsx}"],
    rules: { "no-restricted-imports": "off" },
  },
);
