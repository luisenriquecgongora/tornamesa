import mark from "./assets/mark.png";

/** The gramophone from the app icon, without its tile. scripts/draw_logo.py makes both. */
export function DeckLogo({ size = 40 }: { size?: number }) {
  return <img src={mark} width={size} height={size} alt="" />;
}
