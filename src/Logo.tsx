// The turntable from the app icon (src-tauri/icons/icon.svg), drawn without its tile.
export function DeckLogo({ size = 30 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 100 100" aria-hidden="true">
      <circle cx="44" cy="54" r="36" fill="#14B8A6" />
      <circle cx="44" cy="54" r="26" fill="none" stroke="#0F172A" strokeWidth="2" opacity=".35" />
      <circle cx="44" cy="54" r="10" fill="#F59E0B" />
      <circle cx="44" cy="54" r="2.5" fill="#0F172A" />
      <path d="M86 10 L86 44 L66 62" fill="none" stroke="#F8FAFC" strokeWidth="6" strokeLinecap="round" strokeLinejoin="round" />
      <circle cx="86" cy="10" r="6" fill="#F8FAFC" />
    </svg>
  );
}
