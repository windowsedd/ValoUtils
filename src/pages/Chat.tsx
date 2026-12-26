import { dateLocale } from "@/util/date-locale";
import type { ChatFriend, ChatMessage, ChatRound, SavedChatMatch } from "@/types/chat";
import { LoginRequiredPanel } from "@/components/login-required-panel";
import { invoke } from "@tauri-apps/api/core";
import { reportIpcError } from "@/util/ipc";
import { useLiveGameSession } from "@/components/live-game/live-game-session";
import { getMaps, localize, type MapAsset } from "@/util/valorant-assets";
import { useAgentAssets } from "@/util/use-agent-assets";
import { LuLanguages, LuMessageSquare } from "react-icons/lu";
import { useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { ChatComposer } from "./chat/chat-composer";
import { ChatChannelRail } from "./chat/chat-channel-rail";
import { ChatChannelContext, type ChatRoomMemberView } from "./chat/chat-channel-context";
import {
	ChatConversationList,
	type FriendStatusLabels,
} from "./chat/chat-conversation-list";
import { ChatFriendsPanel } from "./chat/chat-friends-panel";
import {
	chatRoomMembers,
	chatSenderSide,
	chatRosterIdentities,
	chatSenderIdentity,
	formatFriendStatus,
	type ComposerCommandHint,
} from "./chat/chat-model";
import { ChatThread, type ChatThreadSender } from "./chat/chat-thread";
import { useChatController } from "./chat/use-chat-controller";
import { DUMMY_BOT_CID, useDummyBotChat } from "./chat/use-dummy-bot-chat";
import { useChatCommandHints } from "./chat/command-hints";
import { useValorantRunning } from "./chat/use-valorant-running";
import { ChatThreadSkeleton } from "./chat/chat-skeleton";
import valoUtilsIcon from "../../src-tauri/icons/icon.png";
import { PlayerCardAvatar } from "./chat/player-card-avatar";
import { savedMatchList, savedMatchMessages, savedMatchSpeakers, savedSenderOutsideParty, savedSenderSide, savedSpeakerRoster } from "./chat/saved-match-history";
import { buildChatTranscript } from "./chat/chat-summary";
import { exportFileName, type ExportPlayer } from "./chat/chat-export";
import { ChatSummaryCard, SavedChatTools, useChatSummary } from "./chat/saved-chat-tools";
import { useChatTranslation } from "./chat/use-chat-translation";
import { useAutoTranslation } from "./chat/use-auto-translation";
import { ChatHistoryPanel } from "./chat/chat-history-panel";
import { SavedMatchScoreboard } from "./chat/saved-match-scoreboard";
import { useSavedHistoryAccounts } from "./chat/use-saved-history-accounts";
import { PartyCodePanel } from "./chat/party-code-panel";
import { SavedMatchPicker } from "./chat/saved-match-picker";
import { useSavedMatchDetails } from "./chat/use-saved-match-details";
import { SavedMatchHeader, SavedMatchTabs, type SavedMatchTab } from "./chat/saved-match-header";
import { matchLink, onWhisper, openPlayerPage, takeWhisper } from "@/util/deep-links";
import { useDynamicModal } from "@/components/dynamic-modal";
import { Button } from "@/components/ui/button";
import { toast } from "@/util/toast";

/** Stable empty list, so the details hook doesn't see a new array on every render. */
const EMPTY_SAVED: SavedChatMatch[] = [];

const Chat = () => {
	const { t } = useTranslation();
	const controller = useChatController();
	const [friendsDrawerOpen, setFriendsDrawerOpen] = useState(false);
	const [selectedFriendPuuid, setSelectedFriendPuuid] = useState<string | null>(null);
	const friendsDrawerTriggerRef = useRef<HTMLButtonElement | null>(null);
	const composerRef = useRef<HTMLTextAreaElement | null>(null);
	const [botOpen, setBotOpen] = useState(false);
	const { snapshot } = useLiveGameSession();
	const agents = useAgentAssets(
		snapshot?.state === "idle" ? [] : (snapshot?.players ?? []).map((player) => player.characterId),
	);
	const roster = useMemo(
		() => chatRosterIdentities(snapshot?.state === "idle" ? [] : (snapshot?.players ?? [])),
		[snapshot],
	);

	const friendStatusLabels: FriendStatusLabels = {
		offline: t("friends.offline"),
		checking: t("friends.checking"),
		reconnecting: t("friends.reconnecting"),
		inMatch: t("friends.inMatch"),
		agentSelect: t("friends.agentSelect"),
		inLobby: t("friends.inLobby"),
		away: t("friends.away"),
		online: t("friends.online"),
	};
	const selectedConversationTitle =
		controller.selectedFriendConversation?.title || controller.selectedConversation?.title;
	const channel = controller.selectedChannel;
	// History tab: saved match chat, read one room (Team or All) at a time.
	const [historyOpen, setHistoryOpen] = useState(false);
	// Friends → Whisper parks a PUUID; open that friend's chat once the list has them.
	const [whisperPuuid, setWhisperPuuid] = useState<string | null>(() => takeWhisper());
	useEffect(() => onWhisper(() => setWhisperPuuid(takeWhisper())), []);
	useEffect(() => {
		if (!whisperPuuid) return;
		const friend = controller.friends.find((item) => item.puuid.split("@")[0].toLowerCase() === whisperPuuid);
		if (!friend) {
			// A search typed earlier could hide them; the full list loads with the next poll.
			if (controller.friendSearch) controller.setFriendSearch("");
			return;
		}
		setWhisperPuuid(null);
		setHistoryOpen(false);
		setBotOpen(false);
		controller.selectChannel("friends");
		// With no conversation yet, select them so the friend menu offers Message.
		if (!controller.openFriendChat(friend)) setSelectedFriendPuuid(friend.puuid);
	}, [whisperPuuid, controller]);
	// Team chat, All chat or the scoreboard of the saved match being read.
	const [historyTab, setHistoryTab] = useState<SavedMatchTab>("team");
	const historyRoom: "team" | "all" = historyTab === "all" ? "all" : "team";
	const [savedSelection, setSavedSelection] = useState<{ owner: string; matchUuid: string } | null>(null);
	const savedMatches = useSavedMatchDetails(
		controller.summary.savedMatches ?? EMPTY_SAVED,
		controller.summary.ownerPuuid,
		historyOpen && !controller.loginRequired,
	);
	// Every account with saved chat; the signed-in one stays live. Works signed out.
	const history = useSavedHistoryAccounts(
		historyOpen,
		controller.loginRequired ? "" : (controller.summary.ownerPuuid ?? ""),
		savedMatches,
	);
	const historyMatches = history.matches;
	// Opening History shows the newest match until another one is picked.
	const newestSaved = useMemo(() => savedMatchList(historyMatches, historyRoom)[0]?.matchUuid, [historyMatches, historyRoom]);
	const selectedSaved =
		savedSelection && savedSelection.owner === history.owner ? savedSelection.matchUuid : newestSaved;
	const savedMatch = historyOpen
		? historyMatches.find(match => match.matchUuid === selectedSaved)
		: undefined;
	const viewingSaved = !!savedMatch;
	const { showModal, closeModal } = useDynamicModal();
	/** Asks once, then deletes saved match chats one by one; the view moves to the newest. */
	const removeSavedMatches = (matchUuids: string[]) => {
		const count = matchUuids.length;
		if (count === 0) return;
		const remove = async () => {
			closeModal();
			invoke("analytics_track", { args: ["chat:history-remove", JSON.stringify({ count })] }).catch(reportIpcError);
			let removed = 0;
			let failure = "";
			for (const matchUuid of matchUuids) {
				try {
					const reply = await history.remove(matchUuid);
					if (reply.success) {
						removed += 1;
						if (selectedSaved === matchUuid) setSavedSelection(null);
					} else failure ||= reply.error || "";
				} catch (error) {
					reportIpcError(error);
					failure ||= String(error);
				}
			}
			if (removed < count) toast.error(failure || t("chat.removeSavedFailed"));
			if (removed > 0) toast.success(count === 1 ? t("chat.removeSavedDone") : t("chat.removeSavedManyDone", { count: removed }));
		};
		showModal({
			title: count === 1 ? t("chat.removeSavedTitle") : t("chat.removeSavedManyTitle", { count }),
			body: (
				<p className="text-[12px] leading-5 text-(--text-secondary)">
					{count === 1 ? t("chat.removeSavedBody") : t("chat.removeSavedManyBody")}
				</p>
			),
			footer: [
				<Button key="cancel" variant="secondary" onClick={closeModal}>
					{t("common.cancel")}
				</Button>,
				<Button key="remove" variant="destructive" onClick={() => void remove()}>
					{t("chat.removeSaved")}
				</Button>,
			],
		});
	};
	// Riot ID of the account whose saved history is shown. Read once from the
	// local Riot Client and kept only if it is the same account as the history.
	const ownerPuuid = controller.summary.ownerPuuid ?? "";
	const [historyOwner, setHistoryOwner] = useState<{ puuid: string; name: string } | null>(null);
	useEffect(() => {
		if (!historyOpen || !ownerPuuid || historyOwner?.puuid === ownerPuuid) return;
		let active = true;
		invoke<{ sub?: string; acct?: { game_name?: string; tag_line?: string } }>("userinfo_get")
			.then((info) => {
				const name = info?.acct?.game_name ? `${info.acct.game_name}#${info.acct.tag_line ?? ""}` : "";
				const sub = String(info?.sub ?? "").toLowerCase();
				if (active && name && (!sub || sub === ownerPuuid.toLowerCase())) {
					setHistoryOwner({ puuid: ownerPuuid, name });
				}
			})
			.catch(() => {});
		return () => {
			active = false;
		};
	}, [historyOpen, ownerPuuid, historyOwner]);
	const historyOwnerName =
		history.names[history.owner.toLowerCase()] ||
		(historyOwner?.puuid === ownerPuuid && history.owner === ownerPuuid ? historyOwner.name : "");
	const historyMessages = useMemo(() => savedMatchMessages(savedMatch, historyRoom), [savedMatch, historyRoom]);
	const chatTranslation = useChatTranslation(`${savedMatch?.matchUuid ?? ""}:${historyRoom}`, historyMessages);
	const savedSides = useMemo(() => savedMatchSpeakers(savedMatch), [savedMatch]);
	const savedRoster = useMemo(
		() => savedSpeakerRoster(savedSides, history.names),
		[savedSides, history.names],
	);
	const [maps, setMaps] = useState<Map<string, MapAsset> | null>(null);
	useEffect(() => {
		if (maps) return;
		let cancelled = false;
		getMaps()
			.then((loaded) => {
				if (!cancelled) setMaps(loaded);
			})
			.catch(() => {});
		return () => {
			cancelled = true;
		};
	}, [maps]);
	const channelLabels = {
		friends: t("chat.scopeFriends"),
		party: t("chat.scopeParty"),
		team: t("chat.matchTeam"),
		all: t("chat.matchAll"),
	};
	const isFriends = channel === "friends" && !historyOpen;
	// Game rooms only: private messages to friends are never sent off by themselves.
	const autoTranslation = useAutoTranslation(!isFriends && !historyOpen, controller.visibleMessages);
	// The room whose labels the thread uses: the saved room while History is open.
	const viewChannel = historyOpen ? historyRoom : channel;
	const botName = "ValoUtils Bot";
	const bot = useDummyBotChat(isFriends && botOpen, botName);
	const showBot = isFriends && botOpen;
	// The in-game whisper thread with the bot is the same transcript as the
	// pinned test chat, so it is listed once.
	const friendConversations = bot.puuid
		? controller.conversations.filter(
				(conversation) =>
					!`${conversation.participantPuuid} ${conversation.cid}`
						.toLowerCase()
						.includes(bot.puuid.toLowerCase()),
			)
		: controller.conversations;
	const threadTitle = isFriends
		? selectedConversationTitle || channelLabels.friends
		: channelLabels[viewChannel];
	const livePlayers = snapshot && snapshot.state !== "idle" ? snapshot.players : [];
	const roomMembers: ChatRoomMemberView[] = channel === "friends" || historyOpen
		? []
		: chatRoomMembers(livePlayers, channel, snapshot?.state === "party").map((member) => {
				const agent = member.agentId ? agents.get(member.agentId) : undefined;
				const agentName = localize(agent?.name);
				return {
					...member,
					displayName: member.name || agentName || t("chat.unknownPlayer"),
					agentName,
					agentIcon: agent?.icon ?? null,
				};
			});
	const threadSubtitle = controller.selectedFriendConversation
		? formatFriendStatus(controller.selectedFriendConversation, friendStatusLabels, maps).fullText
		: roomMembers.length > 0
			? `${channelLabels[channel]} · ${t("chat.playerCount", { count: roomMembers.length })}`
			: channelLabels[channel];
	const commandHints = useChatCommandHints();
	const formatDay = (time: number) => {
		const date = new Date(time);
		const today = new Date();
		const yesterday = new Date(today.getFullYear(), today.getMonth(), today.getDate() - 1);
		if (date.toDateString() === today.toDateString()) return t("chat.today");
		if (date.toDateString() === yesterday.toDateString()) return t("chat.yesterday");
		return date.toLocaleDateString(dateLocale(), { month: "short", day: "numeric", weekday: "short" });
	};
	const pickCommand = (command: ComposerCommandHint) => {
		controller.setDraft(command.insert);
		requestAnimationFrame(() => composerRef.current?.focus());
	};
	/** The saved match's map art and name, once the map list has loaded. */
	const savedMap = (() => {
		const mapKey = savedMatch?.details?.mapId.toLowerCase();
		if (!mapKey || !maps) return null;
		return maps.get(mapKey) ?? maps.get(mapKey.split("/").filter(Boolean).pop() ?? "") ?? null;
	})();
	/** Match start, else the newest saved line, for the header. */
	const savedStarted = (() => {
		if (!savedMatch) return "";
		const at =
			savedMatch.details?.startMillis ||
			savedMatch.messages.reduce((latest, line) => Math.max(latest, Date.parse(line.timestamp ?? "") || 0), 0) ||
			savedMatch.updatedAt;
		return new Date(at).toLocaleString(dateLocale(), { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" });
	})();
	/** Who wrote saved lines, named from the saved speakers and the history's name list. */
	const savedSpeakers = useMemo(
		() =>
			[...savedRoster.entries()]
				.filter(([puuid]) => savedMatch?.messages.some((line) => line.sender.split("@")[0]!.toLowerCase() === puuid))
				.map(([, speaker]) => ({ name: speaker.name, agentId: speaker.agentId ?? "" })),
		[savedRoster, savedMatch],
	);
	const savedCounts = {
		team: savedMatchMessages(savedMatch, "team").length,
		all: savedMatchMessages(savedMatch, "all").length,
	};
	const describeSender = (message: ChatMessage): ChatThreadSender => {
		const identity = chatSenderIdentity(message, viewingSaved ? savedRoster : roster);
		const agent = identity.agentId ? agents.get(identity.agentId) : undefined;
		const agentName = localize(agent?.name);
		// Only All chat mixes both teams. Saved lines use the sides saved with the match.
		const side =
			viewChannel !== "all"
				? null
				: viewingSaved
					? savedSenderSide(message, savedSides)
					: chatSenderSide(message, livePlayers);
		return {
			side: side ? { kind: side, label: t(side === "ally" ? "chat.ally" : "chat.enemy") } : null,
			name: identity.name || agentName || t("chat.unknownPlayer"),
			agentLabel: !identity.onRoster ? "" : agentName || t("chat.noAgent"),
			agentIcon: agent?.icon ?? null,
			cardId: identity.cardId,
			outsideParty: viewingSaved && savedSenderOutsideParty(message, savedSides),
		};
	};
	const formatRound = (round: ChatRound) => {
		if (round.phase === "pregame") return t("chat.roundAgentSelect");
		if (!round.round) return t("chat.roundInMatch");
		const score =
			round.allyScore == null || round.enemyScore == null
				? ""
				: ` · ${round.allyScore} : ${round.enemyScore}`;
		return `${t("chat.roundNumber", { round: round.round })}${score}`;
	};
	const emptyLabel = historyOpen && !viewingSaved ? t("chat.noSavedMatches") : t(
		{
			friends: "chat.emptyFriends",
			party: "chat.emptyParty",
			team: "chat.emptyTeam",
			all: "chat.emptyAll",
		}[viewChannel],
	);
	// Party, Team and All rooms exist only while the game runs, so with no room
	// open, check for VALORANT: "open the game" beats "no room detected".
	const valorantRunning = useValorantRunning(!isFriends && !historyOpen && !controller.selectedCid);
	const gameClosed = valorantRunning === false;
	const noRoomLabel = gameClosed && viewChannel !== "friends"
		? t("chat.gameClosed")
		: t(
				{
					friends: "chat.noRoom",
					party: "chat.noPartyRoom",
					team: "chat.noTeamRoom",
					all: "chat.noAllRoom",
				}[viewChannel],
			);
	const matchEnded = historyOpen || (!isFriends && controller.selectedConversation?.ended === true);
	const disabledReason = controller.loginRequired
		? t("chat.loginRequiredDesc")
		: historyOpen
			? t("chat.savedReadOnly")
		: matchEnded
			? t("chat.matchEnded")
			: noRoomLabel;
	const placeholder = t(
		{
			friends: "chat.placeholder",
			party: "chat.partyPlaceholder",
			team: "chat.matchTeamPlaceholder",
			all: "chat.matchAllPlaceholder",
		}[viewChannel],
	);
	// markReadError included so a rejected mark-read is visible rather than
	// leaving the badge silently hidden.
	const pageError =
		controller.summaryError || controller.summary.savedHistoryError || controller.friendActionError || controller.markReadError;

	const closeFriendsDrawer = () => {
		setFriendsDrawerOpen(false);
		requestAnimationFrame(() => friendsDrawerTriggerRef.current?.focus());
	};
	const openFriendChat = (friend: ChatFriend) => {
		if (!controller.openFriendChat(friend)) return;
		setSelectedFriendPuuid(null);
		closeFriendsDrawer();
	};

	// Friends sit beside Friends and Party (where you invite); Team, All and
	// History give that width to the conversation.
	const showFriends = !historyOpen && (channel === "friends" || channel === "party");
	const openFriendsDrawer = showFriends
		? (trigger: HTMLButtonElement) => {
				friendsDrawerTriggerRef.current = trigger;
				setFriendsDrawerOpen(true);
			}
		: undefined;
	const conversationFriend = controller.selectedFriendConversation
		? controller.friends.find(
				(friend) =>
					friend.puuid.split("@")[0]!.toLowerCase() ===
					controller.selectedFriendConversation!.participantPuuid.split("@")[0]!.toLowerCase(),
			)
		: undefined;
	const friendActions =
		isFriends && !showBot && controller.selectedFriendConversation ? (
			<>
				{conversationFriend?.isOnline && (
					<Button size="sm" variant="secondary" onClick={() => controller.runFriendAction("invite", conversationFriend)}>
						{t("chat.invite")}
					</Button>
				)}
				<Button
					size="sm"
					variant="secondary"
					onClick={() =>
						openPlayerPage({
							subject: controller.selectedFriendConversation!.participantPuuid.split("@")[0]!,
							gameName: conversationFriend?.gameName,
							tagLine: conversationFriend?.tagLine,
						})
					}
				>
					{t("chat.profile")}
				</Button>
			</>
		) : !isFriends ? (
			<Button
				size="sm"
				variant="secondary"
				data-auto-translate=""
				aria-pressed={autoTranslation.enabled}
				title={autoTranslation.problem === null ? t("chat.autoTranslateHint") : autoTranslation.problem || t("chat.translateChatFailed")}
				className={autoTranslation.enabled ? "border-(--accent-border) bg-(--accent-soft) text-(--accent-selected)" : undefined}
				onClick={() => autoTranslation.setEnabled(!autoTranslation.enabled)}
			>
				<LuLanguages />
				{autoTranslation.problem === null ? t("chat.autoTranslate") : t("chat.autoTranslatePaused")}
			</Button>
		) : undefined;
	const threadLabels = {
		openFriends: t("chat.openFriends"),
		historyLoading: t("chat.historyLoading"),
		historyFailed: t("chat.historyFailed"),
		retryHistory: t("chat.retryHistory"),
		translate: t("chat.translate"),
		translating: t("chat.translating"),
		empty: emptyLabel,
		running: t("chat.commandRunning"),
		formatDay,
		sent: t("chat.sent"),
	};

	const agentNameOf = (agentId: string) => localize(agents.get(agentId)?.name);
	const exportPlayers: ExportPlayer[] = [
		...savedSides.map((speaker) => ({
			name: savedRoster.get(speaker.puuid)?.name ?? speaker.name,
			label: agentNameOf(speaker.agentId) || t("chat.exportHiddenName"),
			outsideParty: speaker.inMyParty === false,
		})),
		// You, in matches whose details aren't in yet.
		{ name: historyOwnerName, label: agentNameOf(savedMatch?.details?.agentId ?? "") || t("chat.exportHiddenName"), outsideParty: false },
	];
	const savedChatRef = useRef<HTMLDivElement | null>(null);
	const savedMapName = localize(savedMap?.name);
	const chatTranscript = () => {
		const details = savedMatch?.details;
		const facts = [
			savedMapName && `Map: ${savedMapName}`,
			details && details.won !== null && `Final score (You - Enemy): ${details.roundsWon}-${details.roundsLost}`,
			`Room: ${historyRoom === "all" ? "All chat (both teams)" : "Team chat (allies only)"}`,
		];
		return buildChatTranscript(
			historyMessages,
			savedSides,
			agentNameOf,
			facts.filter(Boolean).join(" · "),
		);
	};
	const chatSummary = useChatSummary(
		{ owner: history.owner, matchUuid: savedMatch?.matchUuid ?? "", room: historyRoom },
		{ saved: savedMatch?.summaries?.[historyRoom], lines: historyMessages.length, transcript: chatTranscript },
	);
	const historyView = !savedMatch ? (
		<div className="flex min-h-0 flex-1 items-center justify-center px-8 text-center text-[12px] leading-5 text-(--text-muted)">
			{t("chat.noSavedMatches")}
		</div>
	) : (
		<div ref={savedChatRef} className="flex min-h-0 flex-1 flex-col px-3 pt-3">
			<SavedMatchHeader
				details={savedMatch.details}
				map={savedMap}
				started={savedStarted}
				speakers={savedSpeakers}
				labels={{
					savedChat: t("chat.savedMatchChat"),
					detailsPending: t("chat.detailsPending"),
					unknownMap: t("chat.unknownMap"),
					result: {
						win: t("chat.victory"),
						loss: t("chat.defeat"),
						draw: t("chat.drawResult"),
						pending: t("chat.resultPending"),
					},
					youPlayed: (agent) => t("chat.youPlayed", { agent }),
					spoke: (count) => t("chat.playersSpoke", { count }),
					copyLink: t("chat.copyMatchLink"),
					copied: t("settings.copied"),
					remove: t("chat.removeSaved"),
				}}
				onCopyLink={() => {
					invoke("clipboard_set", { args: [matchLink(savedMatch.matchUuid)] }).catch(reportIpcError);
					invoke("analytics_track", { args: ["chat:history-match-link"] }).catch(reportIpcError);
				}}
				onRemove={() => removeSavedMatches([savedMatch.matchUuid])}
			/>
			<SavedMatchTabs
				value={historyTab}
				onChange={setHistoryTab}
				counts={savedCounts}
				labels={{ team: t("chat.teamChatTab"), all: t("chat.allChatTab"), scoreboard: t("chat.matchDetailsTab") }}
				actions={
					historyTab !== "scoreboard" && (
						<SavedChatTools
							source={savedChatRef}
							fileName={exportFileName(savedMapName, savedMatch.details?.startMillis || savedMatch.updatedAt)}
							players={exportPlayers}
							summary={chatSummary}
							translation={chatTranslation}
							disabled={historyMessages.length === 0}
						/>
					)
				}
			/>
			{historyTab !== "scoreboard" && <ChatSummaryCard summary={chatSummary} />}
			{historyTab === "scoreboard" ? (
				<SavedMatchScoreboard key={savedMatch.matchUuid} matchUuid={savedMatch.matchUuid} ownerPuuid={history.owner} />
			) : (
				<ChatThread
					hideHeader
					conversationId={`${savedMatch.matchUuid}:${historyRoom}`}
					title={channelLabels[historyRoom]}
					subtitle=""
					messages={historyMessages}
					systemLines={[]}
					historyLoading={false}
					historyError={null}
					translatedByMessageId={{ ...chatTranslation.translations, ...controller.translatedByMessageId }}
					translationErrorByMessageId={controller.translationErrorByMessageId}
					translatingMessageId={controller.translatingMessageId}
					labels={threadLabels}
					onRetryHistory={controller.retryHistory}
					onTranslate={controller.translateMessage}
					describeSender={describeSender}
					formatRound={formatRound}
				/>
			)}
			{/* Saved chat can't be written to: one quiet line instead of a dead message box. */}
			<p data-saved-read-only="" className="mb-2 mt-1 flex shrink-0 items-center justify-between gap-3 rounded-[8px] bg-(--control)/60 px-3 py-1.5 text-[11px] text-(--text-muted)">
				<span>{t("chat.savedFooter")}</span>
				{historyTab !== "scoreboard" && <span className="truncate">{t("chat.hoverTranslateHint")}</span>}
			</p>
		</div>
	);

	return (
		<div className="flex h-full min-h-0 overflow-hidden bg-(--ground) text-(--ink-dim) animate-fade-in">
			{/* One side column: the channel tabs over that channel's panel. */}
			<div className="flex w-[286px] shrink-0 flex-col border-r border-(--line) bg-(--sidebar)">
			<ChatChannelRail
				selected={channel}
				available={controller.availableChannels}
				labels={channelLabels}
				onSelect={(next) => {
					setHistoryOpen(false);
					controller.selectChannel(next);
				}}
				history={{
					active: historyOpen,
					label: t("chat.history"),
					count: savedMatches.length,
					onOpen: () => {
						setHistoryOpen(true);
						invoke("analytics_track", { args: ["chat:history-open"] }).catch(reportIpcError);
					},
				}}
			/>
			{historyOpen ? (
				<ChatHistoryPanel
					title={t("chat.savedMatchHistory")}
					owner={historyOwnerName}
					accounts={history.accounts}
					selectedAccount={history.owner}
					onAccountChange={(puuid) => {
						history.setOwner(puuid);
						setSavedSelection(null);
						invoke("analytics_track", { args: ["chat:history-account"] }).catch(reportIpcError);
					}}
					labels={{
						owner: t("chat.historyOwner"),
						account: t("chat.historyAccount"),
						matchCount: (count) => t("chat.historyMatchCount", { count }),
					}}
				>
					<SavedMatchPicker
						matches={historyMatches}
						names={history.names}
						channel={historyRoom}
						selected={savedMatch?.matchUuid ?? null}
						onSelect={(matchUuid) => setSavedSelection(matchUuid ? { owner: history.owner, matchUuid } : null)}
						showCurrent={false}
						fill
						onRemove={removeSavedMatches}
						labels={{
							title: t("chat.savedMatchHistory"),
							current: t("chat.currentChat"),
							currentHint: t("chat.currentChatHint"),
							empty: t("chat.noSavedMatches"),
							search: t("chat.searchSavedMatches"),
							noResults: t("chat.noSavedMatchResults"),
							today: t("chat.historyToday"),
							yesterday: t("chat.historyYesterday"),
							counts: (team, all) => t("chat.savedMatchCounts", { team, all }),
							speakers: (count) => t("chat.savedMatchSpeakers", { count }),
							noMessages: t("chat.savedMatchNoMessages"),
							outcome: { win: t("chat.outcomeWin"), loss: t("chat.outcomeLoss"), draw: t("chat.outcomeDraw") },
							unknownSpeaker: t("chat.unknownSender"),
							detailsPending: t("chat.detailsPending"),
							remove: t("chat.removeSaved"),
							select: t("chat.selectSaved"),
							cancel: t("common.cancel"),
							selectAll: t("chat.selectAllSaved"),
							removeSelected: (count) => t("chat.removeSelected", { count }),
						}}
					/>
				</ChatHistoryPanel>
			) : channel === "friends" ? (
				<ChatConversationList
					conversations={friendConversations}
					selectedCid={showBot ? null : controller.selectedCid}
					pinned={
						<button
							type="button"
							aria-current={showBot || undefined}
							onClick={() => setBotOpen(true)}
							className={`relative mb-1 flex w-full items-center gap-2.5 rounded-[8px] border border-dashed px-2 py-2 text-left outline-none transition-colors duration-150 focus-visible:shadow-[0_0_0_2px_var(--accent-soft)] ${
								showBot
									? "border-(--accent-border) bg-[rgba(128,100,233,0.15)]"
									: "border-(--border) hover:bg-(--surface-hover)"
							}`}
						>
							<img src={valoUtilsIcon} alt="" className="size-8 shrink-0 rounded-[6px] bg-(--control) object-contain p-1" />
							<span className="min-w-0 flex-1">
								<span className="block truncate text-[12px] font-medium text-(--text-primary)">{botName}</span>
								<span className="block truncate text-[11px] text-(--text-muted)">{t("chat.dummyBotHint")}</span>
							</span>
						</button>
					}
					statusLabels={friendStatusLabels}
					maps={maps}
					search={controller.conversationSearch}
					searchLabel={t("chat.searchConversations")}
					emptyLabel={t("chat.noConversations")}
					markAsReadLabel={t("chat.markAsRead")}
					onSearchChange={controller.setConversationSearch}
					onSelect={(cid) => {
						setBotOpen(false);
						controller.selectConversation(cid);
					}}
					onMarkRead={controller.markConversationRead}
					loading={controller.loading}
					loadingLabel={t("chat.loading")}
				/>
			) : (
				<ChatChannelContext
					channel={channel}
					title={channelLabels[channel]}
					available={!!controller.selectedCid && !matchEnded}
					// Party codes need VALORANT running (Riot refuses otherwise), so the
					// panel shows only once the game is known to be open: a party room
					// exists, or the process check said so. No flash before it answers.
					history={
						channel === "party" && !controller.loginRequired && (!!controller.selectedCid || valorantRunning === true)
							? <PartyCodePanel />
							: undefined
					}
					members={roomMembers}
					commands={commandHints}
					labels={{
						available: t("chat.available"),
						unavailable: matchEnded ? t("chat.matchEnded") : noRoomLabel,
						members: t("chat.roomMembers"),
						membersEmpty: gameClosed && !controller.selectedCid ? t("chat.roomMembersGameClosed") : t("chat.roomMembersEmpty"),
						allies: t("chat.allies"),
						enemies: t("chat.enemies"),
						ally: t("chat.ally"),
						enemy: t("chat.enemy"),
						you: t("chat.you"),
						noAgent: t("chat.noAgent"),
						commands: t("chat.commands"),
					}}
					onPickCommand={pickCommand}
				/>
			)}
			</div>

			<main className="flex min-w-0 flex-1 flex-col bg-(--background) px-2 pb-2 pt-4">
				<div className="flex min-h-0 flex-1 flex-col overflow-hidden rounded-[8px] border border-(--border) bg-(--surface)">
				{pageError && !controller.loginRequired && !historyOpen && (
					<div role="alert" className="shrink-0 border-b border-(--signal-neg)/25 bg-(--signal-neg)/8 px-3 py-2 text-[11px] text-(--signal-neg)">
						{pageError}
					</div>
				)}

				{controller.summary.relayOnly && !controller.loginRequired && !historyOpen && (
					<div role="status" className="shrink-0 border-b border-(--border) px-3 py-2 text-[11px] text-(--text-muted)">
						{t("chat.relayOnly")}
					</div>
				)}

				{historyOpen ? (
					historyView
				) : controller.loading ? (
					<ChatThreadSkeleton label={t("chat.loading")} />
				) : controller.loginRequired && !showBot ? (
					<LoginRequiredPanel
						onRetry={controller.refreshSummary}
						icon={<LuMessageSquare />}
						title={t("chat.loginRequired")}
						description={t("chat.loginRequiredDesc")}
					>
						<button
							type="button"
							className="h-8 rounded-[6px] border border-(--border) bg-(--control) px-3 text-[12px] font-medium text-(--text-primary) hover:bg-(--surface-hover)"
							onClick={controller.refreshSummary}
						>
							{t("chat.refresh")}
						</button>
						{/* Saved chat is local, so it can be read without signing in. */}
						<button
							type="button"
							className="h-8 rounded-[6px] border border-(--border) bg-(--control) px-3 text-[12px] font-medium text-(--text-primary) hover:bg-(--surface-hover)"
							onClick={() => setHistoryOpen(true)}
						>
							{t("chat.viewSavedChat")}
						</button>
					</LoginRequiredPanel>
				) : (
					<>
						<ChatThread
							conversationId={showBot ? DUMMY_BOT_CID : controller.selectedCid}
							title={showBot ? botName : threadTitle}
							icon={
								showBot ? (
									<img src={valoUtilsIcon} alt="" className="size-7.5 shrink-0 rounded-[6px] bg-(--control) object-contain p-1" />
								) : controller.selectedFriendConversation ? (
									<PlayerCardAvatar
										cardId={controller.selectedFriendConversation.playerCardId}
										name={controller.selectedFriendConversation.title}
										className="size-7.5"
									/>
								) : undefined
							}
							actions={friendActions}
							subtitle={showBot ? t("chat.dummyBotSubtitle") : threadSubtitle}
							messages={showBot ? bot.messages : controller.visibleMessages}
							systemLines={showBot ? [] : controller.systemLines}
							historyLoading={showBot ? false : controller.historyLoading}
							historyError={showBot ? null : controller.historyError}
							translatedByMessageId={showBot || isFriends ? controller.translatedByMessageId : { ...autoTranslation.translations, ...controller.translatedByMessageId }}
							translationErrorByMessageId={controller.translationErrorByMessageId}
							translatingMessageId={controller.translatingMessageId}
							labels={threadLabels}
							onRetryHistory={controller.retryHistory}
							onTranslate={controller.translateMessage}
							describeSender={
								showBot
									? () => ({ name: botName, agentLabel: "BOT", agentIcon: valoUtilsIcon, iconContain: true })
									: isFriends
										? (message) => ({
												name: message.senderName || controller.selectedFriendConversation?.title || "",
												agentLabel: "",
												agentIcon: null,
												cardId: controller.selectedFriendConversation?.playerCardId,
											})
										: describeSender
							}
							notice={
								!isFriends && controller.selectedCid
									? t("chat.joinedRoom", { room: channelLabels[channel] })
									: undefined
							}
							formatRound={isFriends ? undefined : formatRound}
							onOpenFriends={openFriendsDrawer}
						/>
						<ChatComposer
							draft={showBot ? bot.draft : controller.draft}
							disabled={showBot ? false : !controller.selectedCid || matchEnded}
							disabledReason={disabledReason}
							sending={showBot ? bot.sending : controller.sending}
							sendError={showBot ? bot.error : controller.sendError}
							placeholder={showBot ? t("chat.dummyBotPlaceholder") : placeholder}
							sendLabel={t("chat.send")}
							sendingLabel={t("chat.sending")}
							commands={commandHints}
							inputRef={composerRef}
							onDraftChange={showBot ? bot.setDraft : controller.setDraft}
							onSend={showBot ? bot.send : controller.sendMessage}
						/>
					</>
				)}
				</div>
			</main>

			{showFriends && (
			<ChatFriendsPanel
				friends={controller.friends}
				loading={controller.loading}
				search={controller.friendSearch}
				drawerOpen={friendsDrawerOpen}
				selectedFriendPuuid={selectedFriendPuuid}
				pendingFriendPuuid={controller.pendingFriendAction}
				labels={{
					title: t("chat.scopeFriends"),
					search: t("chat.searchFriends"),
					empty: t("chat.noFriends"),
					loading: t("chat.loading"),
					chat: t("chat.friendChat"),
					invite: t("chat.invite"),
					join: t("chat.join"),
					close: t("chat.closeFriends"),
					online: t("chat.online"),
					offline: t("chat.offline"),
					checking: t("friends.checking"),
					reconnecting: t("friends.reconnecting"),
				}}
				statusLabels={friendStatusLabels}
				maps={maps}
				canChat={controller.canOpenFriendChat}
				canInvite={(friend) => friend.isOnline}
				canJoin={(friend) =>
					friend.isOnline &&
					Boolean(friend.partyId) &&
					(friend.partySize === null ||
						friend.maxPartySize === null ||
						friend.partySize < friend.maxPartySize)
				}
				onSearchChange={controller.setFriendSearch}
				onFriendSelect={setSelectedFriendPuuid}
				onClose={closeFriendsDrawer}
				onChat={openFriendChat}
				onInvite={(friend) => controller.runFriendAction("invite", friend)}
				onJoin={(friend) => controller.runFriendAction("join", friend)}
			/>
			)}
		</div>
	);
};

export default Chat;
