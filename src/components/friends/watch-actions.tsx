import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { LuStar } from "react-icons/lu";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { Switch } from "@/components/ui/switch";
import { reportIpcError } from "@/util/ipc";

/** `watchActions` in config.json, read by `friend_watch.rs`. */
export type WatchActions = {
	inviteOnEnd: boolean;
	messageOnEnd: string;
	messageOnStart: string;
};

export const normalizeWatchActions = (value: unknown): WatchActions => {
	const source = value && typeof value === "object" ? (value as Record<string, unknown>) : {};
	const text = (key: string) => (typeof source[key] === "string" ? (source[key] as string) : "");
	return {
		inviteOnEnd: source.inviteOnEnd === true,
		messageOnEnd: text("messageOnEnd"),
		messageOnStart: text("messageOnStart"),
	};
};

const fieldClass =
	"h-8 w-full rounded-[6px] border border-(--border) bg-(--control) px-2.5 text-[12px] text-(--text-primary) outline-none placeholder:text-(--text-muted) focus:border-(--accent) focus:shadow-[0_0_0_2px_var(--accent-soft)]";

/**
 * Friends header button: how many friends are watched, and what happens when
 * one of their matches starts or ends: a whisper you write, and a party invite
 * once they're done. All off until set; the notification itself always shows.
 */
export const WatchActionsButton = ({ watchedCount }: { watchedCount: number }) => {
	const { t } = useTranslation();
	const [actions, setActions] = useState<WatchActions>(normalizeWatchActions(null));
	const [loaded, setLoaded] = useState(false);

	useEffect(() => {
		let active = true;
		invoke<{ watchActions?: unknown }>("config_get_all")
			.then((config) => {
				if (!active) return;
				setActions(normalizeWatchActions(config.watchActions));
				setLoaded(true);
			})
			.catch(() => {});
		return () => {
			active = false;
		};
	}, []);

	const save = (next: WatchActions) => {
		setActions(next);
		invoke("config_set", { args: ["watchActions", next] }).catch(reportIpcError);
	};
	const active = actions.inviteOnEnd || !!actions.messageOnEnd.trim() || !!actions.messageOnStart.trim();

	return (
		<Popover>
			<PopoverTrigger asChild>
				<button
					type="button"
					data-watch-actions=""
					className="flex h-8 shrink-0 items-center gap-1.5 rounded-[8px] border border-(--border) bg-(--control) px-2.5 text-[12px] font-medium text-(--text-secondary) outline-none transition-colors hover:bg-(--surface-hover) hover:text-(--text-primary) focus-visible:shadow-[0_0_0_2px_var(--accent-soft)]"
				>
					<LuStar className={`size-3.5 ${watchedCount > 0 ? "fill-current text-(--signal-warn)" : ""}`} aria-hidden="true" />
					{t("friends.watchActionsButton")}
					<span className="text-[11px] text-(--text-muted) [font-variant-numeric:tabular-nums]">{watchedCount}</span>
					{active && <span aria-hidden="true" className="size-1.5 rounded-full bg-(--signal-pos)" />}
				</button>
			</PopoverTrigger>
			<PopoverContent align="end" className="w-[22rem] p-0">
				<div className="border-b border-(--line) px-3.5 py-2.5">
					<p className="text-[13px] font-semibold text-(--text-primary)">{t("friends.watchActionsTitle")}</p>
					<p className="mt-0.5 text-[11px] leading-4 text-(--text-muted)">
						{watchedCount > 0 ? t("friends.watchActionsDesc", { count: watchedCount }) : t("friends.watchActionsNone")}
					</p>
				</div>
				<fieldset disabled={!loaded} className="flex flex-col gap-3 px-3.5 py-3">
					<p className="text-[11px] font-semibold text-(--text-secondary)">{t("friends.watchOnEnd")}</p>
					<label className="flex items-center justify-between gap-3">
						<span className="min-w-0">
							<span className="block text-[12px] text-(--text-primary)">{t("friends.watchInvite")}</span>
							<span className="block text-[11px] leading-4 text-(--text-muted)">{t("friends.watchInviteHint")}</span>
						</span>
						<Switch
							checked={actions.inviteOnEnd}
							onCheckedChange={(inviteOnEnd) => save({ ...actions, inviteOnEnd })}
							aria-label={t("friends.watchInvite")}
						/>
					</label>
					<label className="flex flex-col gap-1">
						<span className="text-[12px] text-(--text-primary)">{t("friends.watchMessageEnd")}</span>
						<input
							value={actions.messageOnEnd}
							maxLength={300}
							onChange={(event) => setActions({ ...actions, messageOnEnd: event.target.value })}
							onBlur={() => save(actions)}
							placeholder={t("friends.watchMessageEndPlaceholder")}
							className={fieldClass}
						/>
					</label>
					<p className="border-t border-(--line) pt-3 text-[11px] font-semibold text-(--text-secondary)">{t("friends.watchOnStart")}</p>
					<label className="flex flex-col gap-1">
						<span className="text-[12px] text-(--text-primary)">{t("friends.watchMessageStart")}</span>
						<input
							value={actions.messageOnStart}
							maxLength={300}
							onChange={(event) => setActions({ ...actions, messageOnStart: event.target.value })}
							onBlur={() => save(actions)}
							placeholder={t("friends.watchMessageStartPlaceholder")}
							className={fieldClass}
						/>
					</label>
					<p className="text-[11px] leading-4 text-(--text-muted)">{t("friends.watchVariables")}</p>
				</fieldset>
			</PopoverContent>
		</Popover>
	);
};
