import { invoke } from "@tauri-apps/api/core";
import { useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { LuRotateCw } from "react-icons/lu";
import { Button } from "@/components/ui/button";
import { MatchAiPanel } from "@/components/match-ai-panel";
import { openPlayerPage } from "@/util/deep-links";
import { MatchScoreboard, useMatchAssets, useMatchDetails } from "@/components/match-scoreboard";
import { reportIpcError } from "@/util/ipc";

/**
 * A saved match's Match details tab in History: the same view as an opened
 * match on the Matches page — AI analysis, your stat line and accuracy, the
 * scoreboard with duels, and Rounds & kills — from the same `match_details`
 * request and cache. The backend saves it right after the match, so this
 * normally opens without a request, signed in or not.
 */
export const SavedMatchScoreboard = ({ matchUuid, ownerPuuid }: { matchUuid: string; ownerPuuid?: string | null }) => {
	const { t } = useTranslation();
	const { details, errors, ensure } = useMatchDetails();
	const match = details[matchUuid];
	const loaded = useMemo(() => (match ? [match] : []), [match]);
	const assets = useMatchAssets(loaded);
	// Like Matches: the analysis is kept while the tab stays open, and Regenerate asks again.
	const [aiText, setAiText] = useState<string | undefined>();
	const [aiPending, setAiPending] = useState(false);
	const aiPendingRef = useRef(false);

	useEffect(() => {
		invoke("analytics_track", { args: ["chat:history-scoreboard"] }).catch(reportIpcError);
	}, []);

	useEffect(() => {
		ensure(matchUuid, ownerPuuid ?? undefined);
	}, [matchUuid, ownerPuuid, ensure]);

	// Match analysis labels players You / Ally / Enemy from the signed-in
	// account (or, signed out, the one that saved it), so it is offered only when
	// that account played this match.
	const playedBySignedIn = match?.players.some((player) => player.isSelf) ?? false;

	return (
		<section data-saved-scoreboard="" className="flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto px-1 py-3">
			{match && playedBySignedIn && (
				<MatchAiPanel
					details={match}
					assets={assets}
					text={aiText}
					onResult={setAiText}
					pending={aiPending}
					onStart={() => {
						if (aiPendingRef.current) return false;
						aiPendingRef.current = true;
						setAiPending(true);
						return true;
					}}
					onFinish={() => {
						aiPendingRef.current = false;
						setAiPending(false);
					}}
				/>
			)}
			<MatchScoreboard
				details={match}
				assets={assets}
				// Opening starts the request, so anything not loaded or failed is loading.
				loading={!match && !errors[matchUuid]}
				error={errors[matchUuid]}
				highlightPuuid={ownerPuuid ?? undefined}
				onPlayerSelect={openPlayerPage}
				copyPuuid
			/>
			{errors[matchUuid] && (
				<Button size="sm" variant="outline" className="ml-2 self-start" onClick={() => ensure(matchUuid, ownerPuuid ?? undefined)}>
					<LuRotateCw aria-hidden="true" />
					{t("chat.retryHistory")}
				</Button>
			)}
		</section>
	);
};
