/**
 * Multiplies every fixed text size by `--text-scale`, the Text size setting
 * (src/util/appearance.ts). Sizes are written as `text-[11px]` in hundreds of
 * places; this runs after Tailwind, so all of them follow without being edited.
 * Fixed line heights scale too, or larger lines would overlap. Relative sizes
 * (em, %, unitless line heights) already follow their text and are left alone.
 */
const SCALE = "var(--text-scale, 1)";
const FIXED_LENGTH = /\d(?:px|rem)\b/;

export const scaledValue = (property, value) => {
  if (value.includes("--text-scale")) return value;
  const fixed =
    property === "font-size"
      ? FIXED_LENGTH.test(value) || value.startsWith("var(--text-")
      : FIXED_LENGTH.test(value) || value.includes("var(--spacing)");
  return fixed ? `calc(${value} * ${SCALE})` : value;
};

const textScale = () => ({
  postcssPlugin: "valoutils-text-scale",
  OnceExit(root) {
    root.walkDecls(/^(?:font-size|line-height|--tw-leading)$/, (declaration) => {
      declaration.value = scaledValue(declaration.prop, declaration.value);
    });
  },
});
textScale.postcss = true;

export default textScale;
