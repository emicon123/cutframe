import { useThemeStore } from "@/stores/themeStore";

/** The app's logo in the colours of the current theme. Decoration: the name stands beside it. */
export function Logo() {
  const classic = useThemeStore((s) => s.theme === "classic");
  return <img src={classic ? "/logo-classic.svg" : "/logo.svg"} alt="" className="size-6" />;
}
