import { useMemo } from "react";
import { useTranslation } from "react-i18next";
import type { ComposerCommandHint } from "./chat-model";

/**
 * The commands a composer suggests after "." or "/" (the typed prefix is kept):
 * the Chat composer and the Bot page's conversation both use this one list.
 */
export const useChatCommandHints = (): ComposerCommandHint[] => {
	const { t } = useTranslation();
	return useMemo(
		() => [
			{ insert: "/ai ", syntax: t("dummyBot.aiSyntax"), description: t("chat.cmdAi") },
			{ insert: "/ask ", syntax: t("dummyBot.askSyntax"), description: t("chat.cmdAsk") },
			{ insert: "/send ", syntax: t("dummyBot.translateSyntax"), description: t("chat.cmdSend") },
			{ insert: "/tran ", syntax: "/tran [n]", description: t("chat.cmdTran") },
			{ insert: "/ascii ", syntax: t("dummyBot.asciiSyntax"), description: t("chat.cmdAscii") },
			{ insert: "/dodge", syntax: t("dummyBot.dodgeSyntax"), description: t("chat.cmdDodge") },
			{ insert: "/who", syntax: t("dummyBot.whoSyntax"), description: t("chat.cmdWho") },
			{ insert: "/rr", syntax: t("dummyBot.rrSyntax"), description: t("chat.cmdRr") },
			{ insert: "/last", syntax: t("dummyBot.lastSyntax"), description: t("chat.cmdLast") },
			{ insert: "/met", syntax: t("dummyBot.metSyntax"), description: t("chat.cmdMet") },
			{ insert: "/rage ", syntax: t("dummyBot.rageSyntax"), description: t("chat.cmdRage") },
			{ insert: "/bs ", syntax: t("dummyBot.bsSyntax"), description: t("chat.cmdBs") },
			{ insert: "/help ", syntax: t("dummyBot.helpSyntax"), description: t("chat.cmdHelp") },
			{ insert: "/party join ", syntax: t("dummyBot.partyJoinSyntax"), description: t("dummyBot.partyJoinDesc") },
			{ insert: "/party leave", syntax: t("dummyBot.partyLeaveSyntax"), description: t("dummyBot.partyLeaveDesc") },
			{ insert: "/code create", syntax: t("dummyBot.codeCreateSyntax"), description: t("dummyBot.codeCreateDesc") },
		],
		[t],
	);
};
