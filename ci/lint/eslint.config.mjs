// ESLint for the host UI (pc/app) and its Node scripts (pc/scripts).
//
// Lives here, not in pc/, so the tools install from ci/lint/package.json and pc/package.json
// stays as it is. Run from ci/lint:
//
//   npm ci && npm run eslint
//
// The script runs ESLint from pc/ with this file as --config, because ESLint ignores files
// outside its working directory, while this file's imports resolve from ci/lint/node_modules.
//
// The rule set is deliberately small: the TypeScript compiler (`tsc --noEmit`, strict) is the
// main check, and Prettier owns layout. ESLint adds what neither sees: hook rules, unused
// code, and a few mistakes that compile.

import js from "@eslint/js";
import next from "@next/eslint-plugin-next";
import reactHooks from "eslint-plugin-react-hooks";
import globals from "globals";
import tseslint from "typescript-eslint";

export default tseslint.config(
  {
    ignores: ["node_modules/", ".next/", "out/", "src-tauri/", "next-env.d.ts"],
  },
  {
    files: ["app/**/*.{ts,tsx}"],
    extends: [js.configs.recommended, ...tseslint.configs.recommended],
    languageOptions: {
      globals: { ...globals.browser },
      parserOptions: { ecmaFeatures: { jsx: true } },
    },
    plugins: { "react-hooks": reactHooks, "@next/next": next },
    rules: {
      ...next.configs.recommended.rules,
      "react-hooks/rules-of-hooks": "error",
      "react-hooks/exhaustive-deps": "warn",
      "@typescript-eslint/no-unused-vars": ["error", { argsIgnorePattern: "^_", varsIgnorePattern: "^_", caughtErrorsIgnorePattern: "^_" }],
      "@typescript-eslint/consistent-type-imports": ["warn", { fixStyle: "inline-type-imports" }],
      "no-console": ["warn", { allow: ["warn", "error"] }],
      eqeqeq: ["error", "smart"],
    },
  },
  {
    files: ["scripts/**/*.mjs", "*.js", "*.mjs"],
    extends: [js.configs.recommended],
    languageOptions: {
      sourceType: "module",
      globals: { ...globals.node },
    },
    rules: {
      "no-unused-vars": ["error", { argsIgnorePattern: "^_", varsIgnorePattern: "^_", caughtErrorsIgnorePattern: "^_" }],
      eqeqeq: ["error", "smart"],
    },
  }
);
