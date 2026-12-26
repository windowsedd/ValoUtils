import { invoke } from "@tauri-apps/api/core";
import { type CSSProperties, useEffect, useRef, useState, useSyncExternalStore } from "react";
import { useTranslation } from "react-i18next";
import { LuType } from "react-icons/lu";
import {
	appliedSize,
	clampSize,
	CUTE_FONTS,
	type FontId,
	fontStack,
	isFontInstalled,
	loadFont,
	savedCustomFont,
	savedFont,
	savedSize,
	setFont,
	setSize,
	SIZE,
	subscribeSize,
} from "@/util/appearance";
import { FONT_FILE_MAX_MB, FONT_FILE_TYPES, loadFontFile, removeFontFile, savedFontFileName, saveFontFile } from "@/util/font-file";
import { reportIpcError } from "@/util/ipc";
import { toast } from "@/util/toast";

const buttonClass =
	"h-7 rounded-[6px] border border-(--border) bg-(--control) px-2.5 text-[11px] font-medium text-(--text-primary) hover:bg-(--surface-hover) disabled:cursor-not-allowed disabled:opacity-40";

/** Font choices, each written in its own font, and any font installed on this PC. */
export const FontSetting = () => {
	const { t } = useTranslation();
	const [font, setChosen] = useState<FontId>(savedFont);
	const [custom, setCustom] = useState(savedCustomFont);
	const [fileName, setFileName] = useState(savedFontFileName);
	const [reading, setReading] = useState(false);
	const fileInput = useRef<HTMLInputElement>(null);
	// The samples need their fonts; only the letters shown are downloaded.
	useEffect(() => {
		for (const { id } of CUTE_FONTS) void loadFont(id);
		loadFontFile().catch(reportIpcError);
	}, []);
	const choose = (id: FontId) => {
		setChosen(id);
		setFont(id, custom);
		// Never the custom font's name.
		invoke("analytics_track", { args: ["settings:font", JSON.stringify({ font: id })] }).catch(reportIpcError);
	};
	const chooseFile = async (file: File | undefined) => {
		if (!file) return;
		setReading(true);
		try {
			await saveFontFile(file);
			setFileName(file.name);
			choose("file");
		} catch (problem) {
			const reason = typeof problem === "string" ? problem : "broken";
			toast.error(t("settings.fontFileFailed"), { description: t(`settings.fontFileErrors.${reason}`, { max: FONT_FILE_MAX_MB }) });
		} finally {
			setReading(false);
		}
	};
	const removeFile = () => {
		removeFontFile().catch(reportIpcError);
		setFileName("");
		choose("default");
	};
	const options: { id: FontId; name: string }[] = [
		{ id: "default", name: t("settings.fontDefault") },
		...CUTE_FONTS,
		{ id: "custom", name: t("settings.fontCustom") },
		{ id: "file", name: t("settings.fontFile") },
	];
	return (
		<div className="border-b border-(--line) py-3">
			<div className="flex items-start gap-3">
				<div className="mt-0.5 shrink-0 text-[13px] text-(--text-muted)"><LuType /></div>
				<div className="min-w-0">
					<p className="text-[12px] font-medium text-(--text-primary)">{t("settings.font")}</p>
					<p className="mt-0.5 text-[11px] text-(--text-muted)">{t("settings.fontDesc")}</p>
				</div>
			</div>
			<div role="radiogroup" aria-label={t("settings.font")} className="mt-2.5 grid grid-cols-[repeat(auto-fill,minmax(150px,1fr))] gap-1.5 pl-7">
				{options.map(({ id, name }) => {
					const fontFamily = id === "default" ? '"Archivo", "Segoe UI", sans-serif' : (fontStack(id, custom) ?? undefined);
					const style: CSSProperties = { fontFamily, fontSynthesisWeight: CUTE_FONTS.some((item) => item.id === id) ? "none" : "auto", fontFeatureSettings: id === "default" ? '"cv05", "ss01"' : "normal" };
					return (
						<button
							key={id}
							type="button"
							role="radio"
							aria-checked={font === id}
							data-font-option={id}
							onClick={() => (id === "file" && !fileName ? fileInput.current?.click() : choose(id))}
							className={`flex min-w-0 flex-col items-start gap-0.5 rounded-[8px] border px-2.5 py-2 text-left outline-none transition-colors duration-150 focus-visible:shadow-[0_0_0_2px_var(--accent-soft)] ${
								font === id
									? "border-(--accent-border) bg-(--accent-soft) text-(--accent-selected)"
									: "border-(--border) text-(--text-secondary) hover:bg-(--surface-hover) hover:text-(--text-primary)"
							}`}
						>
							<span className="max-w-full truncate text-[13px] font-semibold" style={style}>{name}</span>
							<span className="max-w-full truncate text-[12px] opacity-80" style={style}>Abc 123 可愛 귀여워</span>
						</button>
					);
				})}
			</div>
			<input
				ref={fileInput}
				type="file"
				hidden
				data-font-file-input=""
				accept={FONT_FILE_TYPES.join(",")}
				onChange={(event) => {
					void chooseFile(event.target.files?.[0]);
					// So the same file can be picked again.
					event.target.value = "";
				}}
			/>
			{font === "file" && (
				<div className="mt-2 flex flex-wrap items-center gap-2 pl-7">
					<span className="max-w-64 truncate text-[12px] text-(--text-primary)">{fileName}</span>
					<button type="button" className={buttonClass} disabled={reading} onClick={() => fileInput.current?.click()}>
						{t("settings.fontFileReplace")}
					</button>
					<button type="button" className={buttonClass} disabled={reading} onClick={removeFile}>
						{t("settings.fontFileRemove")}
					</button>
					<p className="basis-full text-[11px] text-(--text-muted)">{t("settings.fontFileHint")}</p>
				</div>
			)}
			{font === "custom" && (
				<div className="mt-2 flex flex-wrap items-center gap-2 pl-7">
					<input
						aria-label={t("settings.fontCustomName")}
						placeholder={t("settings.fontCustomPlaceholder")}
						spellCheck={false}
						maxLength={80}
						value={custom}
						onChange={(event) => {
							setCustom(event.target.value);
							setFont("custom", event.target.value);
						}}
						className="h-7 w-56 rounded-[6px] border border-(--border) bg-(--control) px-2 text-[12px] text-(--text-primary) outline-none placeholder:text-(--text-muted) focus:border-(--accent) focus:shadow-[0_0_0_2px_var(--accent-soft)]"
					/>
					<p role="status" className={`text-[11px] ${custom.trim() && !isFontInstalled(custom) ? "text-(--signal-warn)" : "text-(--text-muted)"}`}>
						{custom.trim() && !isFontInstalled(custom) ? t("settings.fontNotFound") : t("settings.fontCustomHint")}
					</p>
				</div>
			)}
		</div>
	);
};

/** Interface size. It changes on release: resizing mid-drag would move the slider away. */
export const SizeSetting = () => {
	const { t } = useTranslation();
	const [size, setChosen] = useState(savedSize);
	const applied = useSyncExternalStore(subscribeSize, appliedSize, appliedSize);
	const [saved, setSaved] = useState(size);
	const commit = (value: number) => {
		const next = clampSize(value);
		setChosen(next);
		if (next === saved) return;
		setSaved(next);
		setSize(next).catch(reportIpcError);
		invoke("analytics_track", { args: ["settings:size", JSON.stringify({ size: next })] }).catch(reportIpcError);
	};
	return (
		<div className="flex flex-col items-end gap-1">
			<div className="flex items-center gap-2">
				<input
					type="range"
					aria-label={t("settings.size")}
					aria-valuetext={`${size}%`}
					min={SIZE.min}
					max={SIZE.max}
					step={SIZE.step}
					value={size}
					onChange={(event) => setChosen(Number(event.target.value))}
					onPointerUp={(event) => commit(Number(event.currentTarget.value))}
					onKeyUp={(event) => commit(Number(event.currentTarget.value))}
					onBlur={(event) => commit(Number(event.currentTarget.value))}
					className="w-36 accent-(--accent)"
				/>
				<output className="w-10 text-right text-[12px] tabular-nums text-(--text-primary)">{size}%</output>
				<button
					type="button"
					disabled={size === SIZE.default}
					onClick={() => commit(SIZE.default)}
					className={buttonClass}
				>
					{t("settings.sizeReset")}
				</button>
			</div>
			{applied < saved && (
				<p role="status" className="max-w-64 text-right text-[11px] text-(--signal-warn)">{t("settings.sizeLimited", { size: applied })}</p>
			)}
		</div>
	);
};
