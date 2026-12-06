import type { ReactNode } from "react";
import { SelectMenu } from "@/components/select-menu";
import type { SavedHistoryAccount } from "./use-saved-history-accounts";

const shortId = (puuid: string) => `${puuid.slice(0, 8)}…`;

/**
 * Side panel for the History tab: whose saved chat is shown (a picker once more
 * than one account has some) above the saved-match list it is given. Team/All
 * is chosen in the tabs over the thread, next to the scoreboard.
 */
export const ChatHistoryPanel = ({
	title,
	owner,
	accounts = [],
	selectedAccount = "",
	onAccountChange,
	labels,
	children,
}: {
	title: string;
	/** Riot ID of the account this saved history belongs to, once known. */
	owner?: string;
	/** Every account with saved chat on this PC; a picker shows when there is more than one. */
	accounts?: SavedHistoryAccount[];
	selectedAccount?: string;
	onAccountChange?: (puuid: string) => void;
	labels: {
		owner: string;
		account: string;
		matchCount: (count: number) => string;
	};
	children: ReactNode;
}) => (
	<aside aria-label={title} data-chat-history-panel="" className="flex min-h-0 flex-1 flex-col">
		<div className="shrink-0 px-2.5">
			{accounts.length > 1 && onAccountChange ? (
				<div data-history-accounts="">
					<SelectMenu
						value={selectedAccount}
						onChange={onAccountChange}
						ariaLabel={labels.account}
						className="h-8"
						options={accounts.map((account) => ({
							value: account.puuid,
							label: account.name ?? shortId(account.puuid),
							description: labels.matchCount(account.matchCount),
						}))}
					/>
				</div>
			) : (
				owner && (
					<p data-history-owner="" className="truncate px-1 text-[11px] text-(--text-muted)" title={owner}>
						{labels.owner} <span className="font-medium text-(--text-secondary)">{owner}</span>
					</p>
				)
			)}
		</div>
		{children}
	</aside>
);
