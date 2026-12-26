import { dateLocale } from "./date-locale";

const formatUnixMillis = (millis?: number): string =>
  millis ? new Date(millis).toLocaleString(dateLocale(), { dateStyle: "medium", timeStyle: "short" }) : "—";
export default formatUnixMillis;
