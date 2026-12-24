import { LoadingMark } from "@/components/loading";
import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { LuCopy, LuDatabase, LuEraser, LuShieldCheck, LuUserX, LuWrench } from "react-icons/lu";
import { reportIpcError } from "@/util/ipc";
import { toast } from "@/util/toast";

type DbStatus = {
	success: boolean;
	available?: boolean;
	path?: string;
	sizeBytes?: number;
	matches?: number;
	otherMatches?: number;
	timelines?: number;
	accounts?: number;
	keepDays?: number;
	error?: string;
};
type CheckResult = { success: boolean; ok?: boolean; problems?: string[] };
type ActionReply = {
	success: boolean;
	action?: "optimized" | "rebuilt";
	backup?: string | null;
	removedMatches?: number;
	removedTimelines?: number;
	error?: string;
};
type ActionKind = "check" | "repair" | "clearOthers" | "clear";

const buttonClass =
	"flex h-7 shrink-0 items-center gap-1.5 whitespace-nowrap rounded-[6px] border border-(--border) bg-(--control) px-2.5 text-[11px] font-medium text-(--text-primary) transition-colors hover:bg-(--surface-hover) disabled:cursor-not-allowed disabled:opacity-40 [&_svg]:size-3.5";

export const formatBytes = (bytes: number) => {
	if (bytes < 1024) return `${bytes} B`;
	if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
	return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
};

/** A row in the database group: icon, label and description, then a control. */
const Row = ({ icon, label, description, children }: { icon: React.ReactNode; label: string; description: React.ReactNode; children?: React.ReactNode }) => (
	<div className="flex items-center justify-between gap-4 border-b border-(--line) py-2.5 last:border-0">
		<div className="flex min-w-0 items-start gap-3">
			<div className="mt-0.5 shrink-0 text-[13px] text-(--text-muted)">{icon}</div>
			<div className="min-w-0">
				<p className="text-[12px] font-medium text-(--text-primary)">{label}</p>
				<div className="mt-0.5 text-[11px] text-(--text-muted)">{description}</div>
			</div>
		</div>
		{children && <div className="flex shrink-0 items-center gap-2">{children}</div>}
	</div>
);

/**
 * Settings → Advanced → Match database: what `matches.db` holds, and the
 * diagnostics for it (integrity check, repair, clear). It is only a cache of
 * finished matches, so repair may replace a damaged file with an empty one.
 */
export const MatchDbSettings = () => {
	const { t } = useTranslation();
	const [status, setStatus] = useState<DbStatus | null>(null);
	const [check, setCheck] = useState<CheckResult | null>(null);
	const [busy, setBusy] = useState<ActionKind | null>(null);

	const refresh = useCallback(() => {
		invoke<DbStatus>("match_db_status")
			.then(setStatus)
			.catch((error) => setStatus({ success: false, error: String(error) }));
	}, []);

	useEffect(refresh, [refresh]);

	const run = async (kind: ActionKind) => {
		setBusy(kind);
		invoke("analytics_track", { args: [`match_db:${kind}`] }).catch(reportIpcError);
		try {
			if (kind === "check") {
				setCheck(await invoke<CheckResult>("match_db_check"));
			} else {
				const command =
					kind === "repair"
						? "match_db_repair"
						: kind === "clearOthers"
							? "match_db_clear_others"
							: "match_db_clear";
				const reply = await invoke<ActionReply>(command);
				if (!reply.success) throw new Error(reply.error || t("settings.matchDbFailed"));
				setCheck(null);
				toast.success(
					kind === "clear"
						? t("settings.matchDbCleared")
						: kind === "clearOthers"
							? (reply.removedMatches ?? 0) > 0
								? t("settings.matchDbClearedOthers", { matches: reply.removedMatches ?? 0 })
								: t("settings.matchDbClearedOthersNone")
							: reply.action === "rebuilt"
								? t("settings.matchDbRebuilt")
								: t("settings.matchDbOptimized"),
				);
			}
		} catch (error) {
			toast.error(error instanceof Error ? error.message : String(error));
		} finally {
			setBusy(null);
			refresh();
		}
	};

	const available = status?.available === true;
	const otherMatches = status?.otherMatches ?? 0;
	const otherMatchesDescription = !available
		? t("settings.matchDbClearOthersDesc")
		: otherMatches > 0
			? t("settings.matchDbClearOthersDescCount", { count: otherMatches })
			: t("settings.matchDbClearOthersEmpty");
	const summary = !status
		? t("settings.matchDbLoading")
		: available
			? t("settings.matchDbCounts", {
					matches: status.matches ?? 0,
					timelines: status.timelines ?? 0,
					size: formatBytes(status.sizeBytes ?? 0),
					days: status.keepDays ?? 60,
				})
			: t("settings.matchDbUnavailable", { error: status.error ?? "" });

	return (
		<>
			<Row
				icon={<LuDatabase />}
				label={t("settings.matchDbSaved")}
				description={
					<>
						<span data-match-db-summary="" className={status && !available ? "text-(--signal-neg)" : ""}>
							{!status && <LoadingMark className="mr-1.5 inline-block size-3 align-[-1px]" />}
							{summary}
						</span>
						{status?.path && <span className="mt-0.5 block break-all font-mono text-[10px] opacity-80">{status.path}</span>}
					</>
				}
			>
				<button
					type="button"
					className={buttonClass}
					disabled={!status?.path}
					onClick={() => {
						if (!status?.path) return;
						invoke("clipboard_set", { args: [status.path] })
							.then(() => toast.success(t("settings.copied")))
							.catch(reportIpcError);
					}}
				>
					<LuCopy aria-hidden="true" />
					{t("settings.matchDbCopyPath")}
				</button>
			</Row>
			<Row
				icon={<LuShieldCheck />}
				label={t("settings.matchDbCheck")}
				description={
					check ? (
						<span role="status" className={check.ok ? "text-(--signal-pos)" : "text-(--signal-neg)"}>
							{check.ok ? t("settings.matchDbOk") : t("settings.matchDbProblems")}
							{!check.ok && check.problems?.length ? (
								<span className="mt-0.5 block font-mono text-[10px]">{check.problems.slice(0, 3).join(" · ")}</span>
							) : null}
						</span>
					) : (
						t("settings.matchDbCheckDesc")
					)
				}
			>
				<button type="button" className={buttonClass} disabled={busy !== null} onClick={() => run("check")}>
					{busy === "check" ? <LoadingMark className="size-3" /> : <LuShieldCheck aria-hidden="true" />}
					{busy === "check" ? t("settings.matchDbWorking") : t("settings.matchDbCheckButton")}
				</button>
			</Row>
			<Row icon={<LuWrench />} label={t("settings.matchDbRepair")} description={t("settings.matchDbRepairDesc")}>
				<button type="button" className={buttonClass} disabled={busy !== null} onClick={() => run("repair")}>
					{busy === "repair" ? <LoadingMark className="size-3" /> : <LuWrench aria-hidden="true" />}
					{busy === "repair" ? t("settings.matchDbWorking") : t("settings.matchDbRepairButton")}
				</button>
			</Row>
			<Row icon={<LuUserX />} label={t("settings.matchDbClearOthers")} description={otherMatchesDescription}>
				<button
					type="button"
					className={buttonClass}
					disabled={busy !== null || !available || otherMatches === 0}
					onClick={() => run("clearOthers")}
				>
					{busy === "clearOthers" ? <LoadingMark className="size-3" /> : <LuUserX aria-hidden="true" />}
					{busy === "clearOthers" ? t("settings.matchDbWorking") : t("settings.matchDbClearOthersButton")}
				</button>
			</Row>
			<Row icon={<LuEraser />} label={t("settings.matchDbClear")} description={t("settings.matchDbClearDesc")}>
				<button type="button" className={buttonClass} disabled={busy !== null || !available} onClick={() => run("clear")}>
					{busy === "clear" ? <LoadingMark className="size-3" /> : <LuEraser aria-hidden="true" />}
					{busy === "clear" ? t("settings.matchDbWorking") : t("settings.matchDbClearButton")}
				</button>
			</Row>
		</>
	);
};
