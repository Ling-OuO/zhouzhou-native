slint::slint! {
    #[edition = "1.19"]
    import "../../../assets/fonts/Inter.ttf";
    import { AboutSlint, ScrollView } from "std-widgets.slint";

    import { QueuePanel, QueueRow, SungRow, LibraryRow } from "queue.slint";
    export { QueueRow, SungRow, LibraryRow }

    export struct PendingRow {
        request-id: string,
        is-song: bool,
        kind: string,
        title: string,
        nick: string,
        badge: string,
        meta: string,
        flags: string,
        first: bool,
    }

    export struct DanmakuEventRow {
        label: string,
        text: string,
        decision: string,
        time: string,
        song-request: bool,
        raw: string,
        recognition: string,
        rule-hit: string,
        final-action: string,
        meta: string,
    }

    export struct WorkflowRow {
        item-id: string,
        has-title: bool,
        title: string,
        nick: string,
        source: string,
        status: string,
        status-key: string,
        reason: string,
        requested: string,
        updated: string,
        current: bool,
    }

    export struct StatRow {
        index: string,
        title: string,
        value: string,
        meta: string,
        accent: bool, ratio: float,
    }

    export struct FanStatRow {
        index: string,
        nick: string,
        value: string,
        meta: string,
        accent: bool,
    }

    export struct SessionRow {
        id: string,
        created: string,
        status: string,
        summary: string,
        detail: string,
        current: bool,
        ended: bool,
        can-restore: bool,
        can-delete: bool,
    }

    import { DesignTokens } from "design-tokens.slint";
    import { SongNames, SongTitle, TitleCount } from "widgets.slint";
    export { SongNames }
    import { ActionButton, NavButton, MetricCard, TextField, ToggleField, SectionTitle, Label, Hint, Card, SaveRow, Field } from "widgets.slint";
    import { OverlayEditor, DockPreview, LyricsSettingsCard } from "editor.slint";
    export { OverlayDraft, SceneRect, Sticker } from "draft.slint";

    export component ConsoleWindow inherits Window {
        in property <string> window-title: "舟粥电台 · 原生控制台";
        title: root.window-title;
        preferred-width: 1380px;
        preferred-height: 880px;
        min-width: 980px;
        min-height: 610px;
        background: DesignTokens.canvas;

        in-out property <int> tab: 0;

        callback anchor-clock(int, int, int, int);
        in-out property <string> status-key: "standby";
        in-out property <string> status-label: "待开播";
        in-out property <string> status-detail: "尚未开始直播";
        in-out property <string> session-id: "";
        in-out property <bool> has-started: false;
        in-out property <bool> is-live: false;
        in-out property <bool> is-ended: false;
        in-out property <bool> is-singing: false;
        in-out property <bool> is-break: false;
        in-out property <bool> overlay-hidden: false;
        in-out property <bool> locked: false;
        in-out property <string> queue-signature: "";
        in-out property <string> suspended-signature: "";
        in-out property <string> pending-signature: "";
        in-out property <string> workflow-signature: "";
        in-out property <string> sung-signature: "";
        in-out property <string> library-signature: "";
        in-out property <string> library-tags-signature: "";
        in-out property <string> danmaku-signature: "";
        in-out property <string> stats-signature: "";
        in-out property <string> sessions-signature: "";
        in-out property <int> pending-count: 0;
        in-out property <int> queue-count: 0;
        in-out property <int> sung-count: 0;
        in-out property <int> workflow-pending-count: 0;
        in-out property <int> workflow-accepted-count: 0;
        in-out property <int> workflow-playing-count: 0;
        in-out property <int> workflow-completed-count: 0;
        in-out property <int> workflow-failed-count: 0;
        in-out property <int> workflow-skipped-count: 0;
        in-out property <int> library-count: 0;
        in-out property <string> wall-text: "00:00";
        in-out property <string> song-text: "00:00";
        in-out property <string> total-text: "00:00";
        in-out property <string> break-text: "00:00";
        in-out property <string> start-button-label: "开始直播";
        in-out property <string> f1-label: "开始演唱";
        in-out property <string> f2-label: "进入休息";
        in-out property <string> f5-label: "跳过当前歌曲";
        in-out property <string> overlay-button-label: "隐藏叠层";
        in-out property <string> danmaku-status-label: "未配置房间";
        in-out property <string> danmaku-status-detail: "请在直播设置填写抖音/DyHub 房间号";
        in-out property <string> danmaku-room-id: "";
        in-out property <int> danmaku-accepted: 0;
        in-out property <int> danmaku-pending: 0;
        in-out property <string> danmaku-last-message: "";
        in-out property <string> danmaku-recent: "";
        in-out property <int> danmaku-event-count: 0;
        in property <[DanmakuEventRow]> all-danmaku-event;
        pure callback filter-danmaku-event([DanmakuEventRow], bool) -> [DanmakuEventRow];
        out property <[DanmakuEventRow]> danmaku-event-model: root.filter-danmaku-event(root.all-danmaku-event, root.requests-only);

        in-out property <int> stats-total-requests: 0;
        in-out property <string> stats-week-label: "本周";
        in-out property <string> stats-weekly-requests: "0";
        in-out property <string> stats-weekly-sung: "0";
        in-out property <string> stats-total-requests-text: "0";
        in-out property <string> stats-total-sung: "0";
        in-out property <string> stats-session-count: "0";
        in-out property <string> stats-week-range: "";
        in-out property <string> stats-review-total: "0";
        in-out property <string> stats-review-completion: "—";
        in-out property <string> stats-review-rejected: "0";
        in-out property <string> stats-review-failed: "0";
        in-out property <string> stats-review-skipped: "0";
        in-out property <[StatRow]> stats-weekly-hottest-model;
        in-out property <[StatRow]> stats-songs-model;
        in-out property <[FanStatRow]> stats-fans-model;

        in-out property <int> session-count: 0;
        in-out property <[SessionRow]> session-model;
        in-out property <string> confirm-session-action: "";
        in-out property <string> confirm-session-id: "";
        in-out property <string> confirm-session-summary: "";

        in-out property <bool> has-current: false;
        in-out property <string> current-id: "";
        in-out property <string> current-song-id: "";
        in-out property <string> current-kind: "";
        in-out property <string> current-title: "队列还是空的";
        in-out property <string> current-meta: "添加歌曲或等待观众点歌";
        in-out property <string> current-credit: "";
        in property <string> current-artist;
        in-out property <string> current-cue: "";
        in-out property <bool> current-blindbox: false;
        in-out property <bool> current-drawn: false;

        in-out property <string> rename-queue-id: "";
        in-out property <string> rename-queue-title: "";

        function confirm-rename() {
            if SongNames.valid(root.rename-queue-title) && root.rename-queue-requested(root.rename-queue-id, root.rename-queue-title) {
                root.rename-queue-id = "";
            }
        }

        in-out property <bool> has-restore: false;
        in-out property <string> restore-summary: "";

        in-out property <string> notice: "";
        in-out property <bool> notice-error: false;
        in-out property <string> hotkey-warning: "";

        in-out property <[QueueRow]> queue-model;
        in-out property <[QueueRow]> suspended-model;
        in-out property <[PendingRow]> pending-model;
        in property <[WorkflowRow]> all-workflow;
        pure callback filter-workflow([WorkflowRow], string) -> [WorkflowRow];
        out property <[WorkflowRow]> workflow-model: root.filter-workflow(root.all-workflow, root.workflow-filter);
        in-out property <string> workflow-filter: "all";
        in-out property <[SungRow]> sung-model;
        in property <[LibraryRow]> all-library;
        pure callback filter-library([LibraryRow], string, string) -> [LibraryRow];
        out property <[LibraryRow]> library-model: root.filter-library(root.all-library, root.library-query, root.library-tag);

        in-out property <string> song-entry: "";
        in property <[string]> blindbox-tags;
        in-out property <int> queue-section;
        private property <int> records-origin;
        pure callback trimmed(string) -> string;
        pure callback preview-danmaku(string) -> string;
        in-out property <string> library-song-id: "";
        in-out property <string> library-title: "";
        in property <string> original-library-title;
        in-out property <string> library-tags: "";
        in-out property <string> library-artist: "";
        in-out property <string> library-lyricist: "";
        in-out property <string> library-composer: "";
        in-out property <string> library-cue: "";
        in-out property <string> bulk-import-text: "";

        in-out property <bool> setting-auto-approve-enabled: true;
        in-out property <string> setting-auto-approve-level: "5";
        in-out property <bool> setting-fan-club-only: false;
        in-out property <string> setting-queue-max: "0";
        in-out property <string> setting-per-user-max: "0";
        in-out property <string> setting-duplicate-policy: "allow";
        in-out property <string> setting-undo-levels: "1";
        in-out property <string> setting-room-id: "";
        in-out property <bool> setting-auto-start: true;
        in-out property <string> setting-hotkey-start-next: "F1";
        in-out property <string> setting-hotkey-break: "F2";
        in-out property <string> setting-hotkey-draw: "F3";
        in-out property <string> setting-hotkey-undo: "F4";
        in-out property <string> setting-hotkey-resing-or-skip: "F5";
        in-out property <string> setting-hotkey-approve: "F6";
        in-out property <string> setting-hotkey-reject: "F7";
        in-out property <string> setting-hotkey-toggle-hidden: "F9";

        in-out property <bool> live-dirty;
        in-out property <bool> rules-dirty;
        in-out property <bool> keys-dirty;
        in-out property <bool> hotkeys-disabled;
        in-out property <string> active-key-f1: "F1";
        in-out property <string> active-key-f2: "F2";
        in-out property <string> active-key-f3: "F3";
        in-out property <string> active-key-f4: "F4";
        in property <string> undo-label;
        in property <string> undo-token;
        in-out property <string> active-key-f5: "F5";
        in-out property <string> active-key-f6: "F6";
        in-out property <string> active-key-f7: "F7";
        in-out property <string> active-key-f9: "F9";
        callback hotkey-requested(string);
        callback undo-requested(string);
        callback start-requested();
        callback end-requested();
        callback add-song-requested(string) -> bool;
        callback queue-library-requested(string, string) -> bool;
        callback add-blindbox-requested(string) -> bool;

        function queue-song(id: string, title: string) -> bool {
            if id == "" { return root.add-song-requested(title); }
            return root.queue-library-requested(id, title);
        }

        function open-records() {
            root.records-origin = root.tab;
            root.workflow-filter = "all";
            root.tab = 1;
        }
        callback approve-requested(string);
        callback reject-requested(string);
        callback move-queue-requested(string, int);
        callback rename-queue-requested(string, string) -> bool;
        callback remove-queue-requested(string);
        callback suspend-queue-requested(string);
        callback resume-queue-requested(string);
        callback restore-requested();
        callback new-session-requested();
        callback export-session-requested(string);
        callback copy-session-requested(string);
        callback delete-session-requested(string);
        callback dismiss-restore-requested();
        callback toggle-overlay-requested();
        callback open-preview-requested();
        callback open-editor-requested();
        callback edit-library-requested(string);
        callback save-library-requested();
        callback reset-library-form-requested();
        callback delete-library-requested(string);
        callback bulk-import-requested(string);
        callback save-settings-requested();
        callback revert-settings-requested();
        callback refresh-requested();
        in-out property <bool> tray-ready;
        in-out property <bool> tray-pinned;
        callback hide-to-tray();
        callback quit-requested();
        in property <string> app-version;
        in-out property <string> update-phase: "disabled";
        in-out property <string> update-message;
        in-out property <string> update-version;
        in-out property <int> update-progress;
        callback check-update();
        callback download-update();
        callback install-update();
        callback open-release();

        default-font-family: "Microsoft YaHei UI";
        default-font-size: 13px;
        private property <int> queue-start: (root.is-singing || root.paused-song) && root.queue-model.length > 0 ? 1 : 0;
        private property <int> waiting-count: root.queue-model.length - root.queue-start;
        private property <bool> in-queue: root.tab == 0 || root.tab == 2;
        private property <bool> queue-dialog: root.confirm-action != "" || root.rename-queue-id != "";
        private property <bool> inline-notice: root.in-queue && !root.queue-dialog && root.notice != "";
        private property <bool> short-rail: root.height < 708px;
        private property <bool> narrow: root.width < 1200px;
        in-out property <int> dock-tab;
        in-out property <bool> requests-only;
        in property <bool> danmaku-connected;
        in property <bool> setting-review-enabled;
        in property <bool> accepting;
        in property <bool> paused-song;
        in property <string> stats-review-completed;
        in property <string> stats-review-open;
        in property <string> song-duration-text;
        in-out property <float> duration-ms;
        in property <float> song-progress;
        in-out property <string> library-query;
        in-out property <string> library-tag;
        in property <[string]> library-tag-options;
        in-out property <string> library-duration;
        in-out property <string> library-aliases;
        in-out property <bool> library-blindbox: true;
        private property <string> confirm-action;
        callback restore-session-requested(string);
        callback reconnect-requested();
        callback open-data-requested();
        callback clear-requested();
        callback recording-changed(bool);
        callback feedback(string,bool);
        callback request-result(string, string, string, string, int);
        private property <string> result-status;
        private property <string> result-detail;
        private property <string> result-caption;
        private property <bool> result-shown;
        result-timer := Timer { running: false; interval: 2800ms; triggered => { self.stop(); root.result-shown = false; } }
        request-result(status, nick, title, reason, position) => {
            root.result-status = status;
            root.result-caption = status == "success" ? "点歌成功    第 " + position + " 位"
                : status == "pending" ? reason : "点歌失败    " + reason;
            root.result-detail = (nick == "" ? "" : nick + "  ·  ") + title;
            root.result-shown = true;
            if result-timer.running { result-timer.restart(); } else { result-timer.start(); }
        }
        callback switches-requested(bool,bool);
        saver := Timer { running: false; interval: 450ms; triggered => { self.stop(); root.save-settings-requested(); } }
        function schedule-save() { if saver.running { saver.restart(); } else { saver.start(); } }
        toast := Timer { running: false; interval: 2200ms; triggered => { self.stop(); root.notice = ""; } }
        callback restart-toast();
        restart-toast => { if toast.running { toast.restart(); } else { toast.start(); } }
        in-out property <string> library-dialog: "";
        private property <string> library-delete-id;
        private property <string> library-delete-title;

        // Match complete tags, including tags loaded with the old " / " separator.
        private property <string> library-tag-list: ("," + root.library-tags + ",")
            .replace-all("，", ",").replace-all("、", ",").replace-all("/", ",")
            .replace-all(";", ",").replace-all("；", ",")
            .replace-all(" ,", ",").replace-all(", ", ",");

        pure function library-has-tag(tag: string) -> bool {
            return root.library-tag-list.replace-all("," + tag + ",", ",") != root.library-tag-list;
        }

        function library-toggle-tag(tag: string) {
            if root.library-has-tag(tag) {
                // Strip the boundary commas from the single-line field.
                root.library-tags = ("\n" + root.library-tag-list.replace-all("," + tag + ",", ",") + "\n")
                    .replace-all("\n,", "").replace-all(",\n", "").replace-all("\n", "");
            } else {
                root.library-tags = root.library-tags == "" ? tag : root.library-tags + ", " + tag;
            }
        }
        private property <int> recording-index: -1;
        private property <string> recording-error;
        private property <bool> settings-keys-visible: root.tab == 6;
        changed settings-keys-visible => {
            if !root.settings-keys-visible { root.cancel-recording(); }
        }
        private property <[string]> shortcut-labels: [
            "开始演唱 / 完成本首", "进入 / 退出休息", "揭晓盲盒", "撤销上一步",
            "跳过当前歌曲", "通过当前待审", "拒绝当前待审", "隐藏 / 显示叠层"
        ];
        private property <[string]> shortcut-values: [
            root.setting-hotkey-start-next,
            root.setting-hotkey-break,
            root.setting-hotkey-draw,
            root.setting-hotkey-undo,
            root.setting-hotkey-resing-or-skip,
            root.setting-hotkey-approve,
            root.setting-hotkey-reject,
            root.setting-hotkey-toggle-hidden
        ];

        function settings-rules-edited() {
            root.rules-dirty = true;
            root.schedule-save();
        }

        function begin-recording(index: int) {
            if root.recording-index < 0 {
                root.recording-index = index;
                root.recording-changed(true);
            } else {
                root.recording-index = index;
            }
            root.recording-error = "";
        }

        function cancel-recording() {
            if root.recording-index >= 0 {
                root.recording-index = -1;
                root.recording-changed(false);
            }
            root.recording-error = "";
        }

        function reset-shortcuts() {
            root.cancel-recording();
            root.setting-hotkey-start-next = "F1";
            root.setting-hotkey-break = "F2";
            root.setting-hotkey-draw = "F3";
            root.setting-hotkey-undo = "F4";
            root.setting-hotkey-resing-or-skip = "F5";
            root.setting-hotkey-approve = "F6";
            root.setting-hotkey-reject = "F7";
            root.setting-hotkey-toggle-hidden = "F9";
            root.keys-dirty = true;
            root.schedule-save();
        }

        pure function function-key-name(code: string) -> string {
            if code == Key.F1 { return "F1"; }
            if code == Key.F2 { return "F2"; }
            if code == Key.F3 { return "F3"; }
            if code == Key.F4 { return "F4"; }
            if code == Key.F5 { return "F5"; }
            if code == Key.F6 { return "F6"; }
            if code == Key.F7 { return "F7"; }
            if code == Key.F8 { return "F8"; }
            if code == Key.F9 { return "F9"; }
            if code == Key.F10 { return "F10"; }
            if code == Key.F11 { return "F11"; }
            if code == Key.F12 { return "F12"; }
            if code == Key.F13 { return "F13"; }
            if code == Key.F14 { return "F14"; }
            if code == Key.F15 { return "F15"; }
            if code == Key.F16 { return "F16"; }
            if code == Key.F17 { return "F17"; }
            if code == Key.F18 { return "F18"; }
            if code == Key.F19 { return "F19"; }
            if code == Key.F20 { return "F20"; }
            if code == Key.F21 { return "F21"; }
            if code == Key.F22 { return "F22"; }
            if code == Key.F23 { return "F23"; }
            if code == Key.F24 { return "F24"; }
            return "";
        }

        function record-shortcut(value: string) {
            if root.recording-index < 0 { return; }
            if value == "" {
                root.recording-error = "请单独按下 F1 至 F24 中的一个键";
                return;
            }
            if root.shortcut-values[root.recording-index] == value {
                root.cancel-recording();
                return;
            }
            if root.setting-hotkey-start-next == value {
                root.recording-error = value + " 已用于「" + root.shortcut-labels[0] + "」，请换一个键";
                return;
            }
            if root.setting-hotkey-break == value {
                root.recording-error = value + " 已用于「" + root.shortcut-labels[1] + "」，请换一个键";
                return;
            }
            if root.setting-hotkey-draw == value {
                root.recording-error = value + " 已用于「" + root.shortcut-labels[2] + "」，请换一个键";
                return;
            }
            if root.setting-hotkey-undo == value {
                root.recording-error = value + " 已用于「" + root.shortcut-labels[3] + "」，请换一个键";
                return;
            }
            if root.setting-hotkey-resing-or-skip == value {
                root.recording-error = value + " 已用于「" + root.shortcut-labels[4] + "」，请换一个键";
                return;
            }
            if root.setting-hotkey-approve == value {
                root.recording-error = value + " 已用于「" + root.shortcut-labels[5] + "」，请换一个键";
                return;
            }
            if root.setting-hotkey-reject == value {
                root.recording-error = value + " 已用于「" + root.shortcut-labels[6] + "」，请换一个键";
                return;
            }
            if root.setting-hotkey-toggle-hidden == value {
                root.recording-error = value + " 已用于「" + root.shortcut-labels[7] + "」，请换一个键";
                return;
            }
            if root.recording-index == 0 { root.setting-hotkey-start-next = value; }
            if root.recording-index == 1 { root.setting-hotkey-break = value; }
            if root.recording-index == 2 { root.setting-hotkey-draw = value; }
            if root.recording-index == 3 { root.setting-hotkey-undo = value; }
            if root.recording-index == 4 { root.setting-hotkey-resing-or-skip = value; }
            if root.recording-index == 5 { root.setting-hotkey-approve = value; }
            if root.recording-index == 6 { root.setting-hotkey-reject = value; }
            if root.recording-index == 7 { root.setting-hotkey-toggle-hidden = value; }
            root.cancel-recording();
            root.keys-dirty = true;
            root.schedule-save();
        }
        private property <int> stats-ranking: 0;
        private property <[StatRow]> stats-ranked-songs: root.stats-ranking == 0
            ? root.stats-weekly-hottest-model : root.stats-songs-model;

        function clear-session-confirmation() {
            root.confirm-session-action = "";
            root.confirm-session-id = "";
            root.confirm-session-summary = "";
        }
        HorizontalLayout {
            x: 0px;
            y: 0px;
            width: root.width;
            height: root.height;
            Rectangle {
                width: root.narrow ? 172px : 190px;
                background: DesignTokens.rail;
                Rectangle { x: parent.width - 1px; width: 1px; background: DesignTokens.line; }
                VerticalLayout {
                    x: 0; y: 0; width: parent.width; height: parent.height;
                    padding: root.narrow ? 8px : 12px; padding-top: 16px; padding-bottom: 12px; spacing: root.short-rail ? 2px : 4px;
                    HorizontalLayout {
                        height: 36px; padding-left: 12px; spacing: 12px;
                        Rectangle { width: 36px; border-radius: 12px; background: DesignTokens.accent;
                            Image { width: 22px; height: 22px; source: @image-url("icons/radio.svg"); colorize: white; }
                        }
                        Text { vertical-alignment: center; text: "舟粥电台"; font-weight: 700; font-size: 18px; color: DesignTokens.ink; horizontal-stretch: 1; }
                    }
                    Rectangle { height: root.short-rail ? 8px : 16px; }
                    NavButton {
                        label: "导播台"; compact: root.short-rail; icon: @image-url("icons/panels-top-left.svg");
                        selected: root.tab == 0;
                        clicked => { root.tab = 0; root.queue-section = 0; root.dock-tab = 0; }
                    }
                    NavButton {
                        label: "点歌队列"; compact: root.short-rail; nested: true;
                        selected: root.tab == 2 || root.tab == 1; hint: root.waiting-count;
                        clicked => { root.queue-section = 0; root.tab = 2; }
                    }
                    NavButton {
                        label: "待审核"; compact: root.short-rail; nested: true;
                        selected: root.tab == 12; hint: root.pending-count;
                        attention: root.pending-count > 0;
                        clicked => { root.dock-tab = 0; root.tab = 12; }
                    }
                    NavButton {
                        label: "弹幕事件"; compact: root.short-rail; nested: true;
                        selected: root.tab == 9; hint: root.danmaku-event-count;
                        clicked => { root.dock-tab = 1; root.tab = 9; }
                    }
                    NavButton {
                        label: "本地曲库"; compact: root.short-rail; icon: @image-url("icons/library.svg");
                        selected: root.tab == 3; hint: root.library-count;
                        clicked => { root.tab = 3; }
                    }
                    NavButton {
                        label: "场次统计"; compact: root.short-rail; icon: @image-url("icons/chart-no-axes-column.svg");
                        selected: root.tab == 10;
                        clicked => { root.tab = 10; }
                    }
                    NavButton {
                        label: "点歌统计"; compact: root.short-rail; nested: true;
                        selected: root.tab == 13;
                        clicked => { root.tab = 13; }
                    }
                    NavButton {
                        label: "直播管理"; compact: root.short-rail; nested: true;
                        selected: root.tab == 11;
                        clicked => { root.tab = 11; }
                    }
                    NavButton {
                        label: "叠层编辑"; compact: root.short-rail; icon: @image-url("icons/monitor.svg");
                        selected: root.tab == 7;
                        clicked => { root.tab = 7; }
                    }
                    NavButton {
                        label: "直播设置"; compact: root.short-rail; icon: @image-url("icons/settings.svg");
                        selected: root.tab == 4;
                        clicked => { root.tab = 4; }
                    }
                    NavButton {
                        label: "点歌规则"; compact: root.short-rail; nested: true;
                        selected: root.tab == 5;
                        clicked => { root.tab = 5; }
                    }
                    NavButton {
                        label: "快捷键"; compact: root.short-rail; nested: true;
                        selected: root.tab == 6; hint: root.hotkey-warning != "" ? "!" : "";
                        clicked => { root.tab = 6; }
                    }
                    NavButton {
                        label: "关于与许可"; compact: root.short-rail; nested: true;
                        hint: root.update-phase == "available" || root.update-phase == "ready" ? "新" : "";
                        attention: true;
                        selected: root.tab == 8;
                        clicked => { root.tab = 8; }
                    }
                    Rectangle { vertical-stretch: 1; }
                    if root.hotkey-warning != "" : Hint { text: root.hotkey-warning; wrap: no-wrap; overflow: elide; min-width: 0px; color: #b45309; }
                    Rectangle {
                        height: 40px; background: DesignTokens.subtle; border-radius: 8px;
                        HorizontalLayout { padding-left: 12px; padding-right: 12px; spacing: 8px;
                            Rectangle { width: 8px; Rectangle { height: 8px; border-radius: 4px; background: root.danmaku-connected ? DesignTokens.live : DesignTokens.muted; } }
                            Label { text: root.danmaku-connected ? "弹幕已连接" : root.danmaku-status-label; overflow: elide; horizontal-stretch: 1; }
                            Rectangle {
                                width: 15px;
                                Image { source: @image-url("icons/settings.svg"); width: 15px; height: 15px; colorize: DesignTokens.muted; }
                            }
                        }
                        TouchArea { mouse-cursor: pointer; clicked => { root.tab = 4; } }
                    }
                    HorizontalLayout {
                        height: 32px; spacing: 4px;
                        ActionButton { label: root.tray-ready ? "隐藏到托盘" : "最小化"; exit-style: true; quiet: true; compact: true; clicked => { root.hide-to-tray(); } }
                        ActionButton { label: "退出"; exit-style: true; icon: @image-url("icons/log-out.svg"); quiet: true; compact: true; clicked => { root.save-settings-requested(); root.quit-requested(); } }
                    }
                }
            }
            Rectangle {
                horizontal-stretch: 1; min-width: 0px;
                VerticalLayout {
                    x: (parent.width - self.width) / 2; y: 0px; height: parent.height; width: min(1480px, parent.width - (root.narrow ? 28px : 44px));
                    padding-top: root.short-rail ? 10px : 16px; padding-bottom: root.short-rail ? 12px : 16px; spacing: root.short-rail ? 10px : 16px;
                    HorizontalLayout {
                        height: 40px; spacing: root.narrow ? 8px : 12px;
                        Text { vertical-alignment: center; text: root.tab == 2 ? "点歌队列" : root.tab == 9 ? "弹幕事件" : root.tab == 12 ? "待审核" : root.tab == 11 ? "直播管理" : root.tab == 13 ? "点歌统计" : root.tab == 8 ? "关于与许可" : root.tab == 4 ? "直播设置" : root.tab == 5 ? "点歌规则" : root.tab == 6 ? "快捷键" : root.tab == 0 ? "导播台" : root.tab == 1 ? "点歌记录" : root.tab == 3 ? "本地曲库" : root.tab == 10 ? "场次统计" : root.tab == 7 ? "叠层编辑" : "设置"; font-size: 20px; font-weight: 700; color: DesignTokens.ink; }
                        Rectangle {
                            width: live-caption.preferred-width + 30px;
                            Rectangle {
                                height: 26px;
                                border-radius: 7px;
                                background: root.is-live ? (root.is-break ? #ffefd1 : #ddf5eb) : DesignTokens.line;
                                Rectangle {
                                    x: 9px;
                                    width: 6px;
                                    height: 6px;
                                    border-radius: 3px;
                                    background: root.is-live ? (root.is-break ? #b06b0f : DesignTokens.live) : DesignTokens.muted;
                                }
                                live-caption := Label {
                                    x: 21px;
                                    width: self.preferred-width;
                                    text: root.is-ended ? "已结束" : root.is-break ? "休息中" : root.is-live ? "直播中" : "待开播";
                                    color: root.is-live ? (root.is-break ? #93570a : #11684f) : DesignTokens.sub;
                                    font-size: 12px;
                                    font-weight: 600;
                                }
                            }
                        }
                        if root.inline-notice : Label {
                            text: root.notice;
                            wrap: word-wrap;
                            overflow: elide;
                            horizontal-stretch: 1;
                            min-width: 0px;
                            font-size: 12px;
                            font-weight: 600;
                            color: root.notice-error ? DesignTokens.danger : DesignTokens.accent;
                        }
                        if root.has-started && !root.inline-notice : Label {
                            text: "直播 " + root.wall-text + "    纯唱 " + root.total-text + "    已唱 " + root.sung-count + " 首";
                            font-size: root.narrow ? 12px : 13px;
                            color: DesignTokens.sub;
                            overflow: elide;
                            min-width: 0px;
                            horizontal-stretch: 1;
                        }
                        if !root.has-started && !root.inline-notice : Rectangle { horizontal-stretch: 1; }
                        ActionButton {
                            label: root.accepting ? "停止点歌" : "恢复点歌";
                            icon: root.accepting ? @image-url("icons/pause.svg") : @image-url("icons/play.svg");
                            action-id: root.accepting ? "stop" : "resume";
                            selected: !root.accepting;
                            primary: !root.accepting;
                            clicked => { root.switches-requested(!root.accepting, root.setting-review-enabled); }
                        }
                        ToggleField {
                            controlled: true;
                            width: 96px;
                            label: "点歌审核";
                            checked: root.setting-review-enabled;
                            toggled => { root.switches-requested(root.accepting, !root.setting-review-enabled); }
                        }
                        ToggleField {
                            controlled: true;
                            width: root.hotkeys-disabled ? 96px : 126px;
                            label: "显示叠层" + (root.hotkeys-disabled ? "" : " " + root.active-key-f9);
                            checked: !root.overlay-hidden;
                            toggled => { root.toggle-overlay-requested(); }
                        }
                    }
                    if root.in-queue : FocusScope {
                        vertical-stretch: 1;
                        min-height: 0px;
                        min-width: 0px;
                        property <bool> dialog-open: root.queue-dialog;
                        init => { if !self.dialog-open { self.focus(); } }
                        changed dialog-open => { if !self.dialog-open { self.focus(); } }
                        capture-key-pressed(event) => {
                            if self.dialog-open { return reject; }
                            if event.modifiers.control && event.text.to-lowercase() == "k" {
                                queue.focus-entry();
                                return accept;
                            }
                            return reject;
                        }
                        HorizontalLayout {
                            spacing: root.narrow ? 12px : 16px;
                            VerticalLayout {
                                spacing: root.short-rail ? 10px : 14px;
                                horizontal-stretch: 1;
                                min-width: 0px;
                                if root.has-restore : HorizontalLayout {
                                    spacing: 8px;
                                    height: 32px;
                                    Label { text: root.restore-summary; overflow: elide; min-width: 0px; horizontal-stretch: 1; }
                                    ActionButton { label: "恢复上一场"; selected: true; compact: true; clicked => { root.confirm-action = "restore"; } }
                                    ActionButton { label: "忽略"; quiet: true; compact: true; clicked => { root.dismiss-restore-requested(); } }
                                }
                                player := Rectangle {
                                    property <bool> compact: self.width < 610px;
                                    property <bool> needs-draw: root.current-blindbox && !root.current-drawn && !root.is-singing && !root.is-ended;
                                    property <bool> can-sing: root.has-current && !root.is-ended;
                                    property <string> action-label: root.is-ended ? root.start-button-label
                                        : root.is-break ? (root.paused-song ? "继续演唱" : "结束休息")
                                        : self.needs-draw ? "揭晓盲盒" : root.is-singing ? "完成本首"
                                        : self.can-sing ? (root.is-live ? "开始演唱" : "开播并演唱")
                                        : root.is-live ? "添加歌曲" : root.start-button-label;
                                    property <string> action-key: root.is-ended ? "" : root.is-break ? root.active-key-f2
                                        : self.needs-draw ? root.active-key-f3 : self.can-sing ? root.active-key-f1 : "";
                                    height: root.short-rail ? 146px : 166px;
                                    border-radius: 14px;
                                    background: DesignTokens.surface;
                                    border-color: DesignTokens.line;
                                    border-width: 1px;
                                    VerticalLayout {
                                        x: 0px;
                                        y: 0px;
                                        width: player.width;
                                        height: player.height;
                                        padding: player.compact || root.short-rail ? 14px : 20px;
                                        spacing: 8px;
                                        HorizontalLayout {
                                            spacing: 10px;
                                            Rectangle {
                                                width: status-caption.preferred-width + 18px;
                                                height: 25px;
                                                border-radius: 7px;
                                                background: root.is-ended ? DesignTokens.subtle : root.is-break ? #fff4dc
                                                    : root.is-singing ? #def8ee : DesignTokens.selected;
                                                status-caption := Label {
                                                    text: root.is-ended ? "本场" : root.is-break ? "休息 " + root.break-text
                                                        : root.is-singing ? "演唱中" : player.needs-draw ? "盲盒"
                                                        : root.has-current ? "待开唱" : root.is-live ? "空闲" : "待开播";
                                                    font-size: 12px;
                                                    font-weight: 600;
                                                    color: root.is-ended ? DesignTokens.sub : root.is-break ? #955305
                                                        : root.is-singing ? #086a51 : DesignTokens.accent;
                                                    horizontal-alignment: center;
                                                }
                                            }
                                            SongTitle {
                                                text: root.is-ended ? "本场已结束" : root.has-current ? root.current-title : "等待点歌";
                                                copyable: player.can-sing && SongNames.current-copyable;
                                                show-icon: true;
                                                font-size: player.compact ? 21px : 24px;
                                                font-weight: 700;
                                                horizontal-stretch: 1;
                                                min-width: 0px;
                                                overflow: elide;
                                            }
                                            if root.has-current && !root.is-ended : Label {
                                                text: root.song-text;
                                                font-family: "Inter";
                                                font-size: player.compact ? 18px : 21px;
                                                font-weight: 650;
                                            }
                                            if root.has-current && !root.is-ended : Label {
                                                text: root.duration-ms > 0 ? "/  " + root.song-duration-text : "时长未知";
                                                color: DesignTokens.muted;
                                                font-size: 13px;
                                            }
                                        }
                                        HorizontalLayout {
                                            spacing: 10px;
                                            height: 20px;
                                            Label {
                                                text: root.is-ended ? "已唱 " + root.sung-count + " 首  ·  演唱 " + root.total-text
                                                    : !root.has-current ? (root.pending-count > 0 ? "还有 " + root.pending-count + " 条点歌等待审核" : "可以手动加歌，或等待观众点歌")
                                                    : root.current-meta + (root.current-credit == "" ? ""
                                                        : "  ·  " + (player.compact && root.current-artist != "" ? root.current-artist : root.current-credit));
                                                color: DesignTokens.sub;
                                                horizontal-stretch: 1;
                                                min-width: 0px;
                                                overflow: elide;
                                            }
                                            if root.current-cue != "" && !root.is-ended : Label {
                                                text: root.current-cue;
                                                max-width: player.width * 0.44;
                                                color: DesignTokens.accent;
                                                overflow: elide;
                                            }
                                        }
                                        Rectangle {
                                            height: 4px;
                                            border-radius: 2px;
                                            background: DesignTokens.line;
                                            Rectangle {
                                                x: 0px;
                                                width: parent.width * root.song-progress;
                                                border-radius: 2px;
                                                background: root.is-break ? #d49523 : DesignTokens.accent;
                                            }
                                        }
                                        HorizontalLayout {
                                            height: 36px;
                                            spacing: player.compact ? 5px : 8px;
                                            ActionButton {
                                                label: player.action-label;
                                                action-id: root.current-id + "/" + player.action-label;
                                                key-label: root.hotkeys-disabled ? "" : player.action-key;
                                                primary: true;
                                                icon: root.is-ended ? @image-url("icons/radio.svg")
                                                    : root.is-break ? @image-url("icons/play.svg")
                                                    : player.needs-draw ? @image-url("icons/box.svg")
                                                    : root.is-singing ? @image-url("icons/check.svg")
                                                    : root.is-live && !root.has-current ? @image-url("icons/plus.svg") : @image-url("icons/play.svg");
                                                clicked => {
                                                    if root.is-ended { root.start-requested(); }
                                                    else if root.is-break { root.hotkey-requested("F2"); }
                                                    else if player.needs-draw { root.hotkey-requested("F3"); }
                                                    else if player.can-sing { root.hotkey-requested("F1"); }
                                                    else if root.is-live { queue.focus-entry(); }
                                                    else { root.start-requested(); }
                                                }
                                            }
                                            if root.is-live && !root.is-break : ActionButton {
                                                label: "休息";
                                                key-label: root.hotkeys-disabled ? "" : root.active-key-f2;
                                                clicked => { root.hotkey-requested("F2"); }
                                            }
                                            if player.can-sing && !root.is-break : ActionButton {
                                                label: "跳过";
                                                action-id: root.current-id;
                                                key-label: root.hotkeys-disabled ? "" : root.active-key-f5;
                                                clicked => { root.hotkey-requested("F5"); }
                                            }
                                            if !root.is-ended && !root.is-break : ActionButton {
                                                label: root.undo-label == "" ? "撤销" : root.undo-label;
                                                enabled: root.undo-token != "";
                                                action-id: root.undo-token;
                                                key-label: root.hotkeys-disabled ? "" : root.active-key-f4;
                                                quiet: true;
                                                clicked => { root.undo-requested(root.undo-token); }
                                            }
                                            Rectangle { horizontal-stretch: 1; }
                                            if !root.is-live && player.can-sing : ActionButton {
                                                label: "仅开播";
                                                clicked => { root.start-requested(); }
                                            }
                                            if root.is-live : ActionButton {
                                                label: "结束直播";
                                                quiet: true;
                                                danger: true;
                                                clicked => { root.confirm-action = "end"; }
                                            }
                                            if root.is-ended : ActionButton {
                                                label: "查看场次";
                                                clicked => { root.tab = 11; }
                                            }
                                        }
                                    }
                                }

                                queue := QueuePanel {
                                    vertical-stretch: 1;
                                    rows: root.queue-model;
                                    suspended: root.suspended-model;
                                    sung: root.sung-model;
                                    first-position: root.queue-start;
                                    on-break: root.is-break;
                                    expanded: root.tab == 2;
                                    section <=> root.queue-section;
                                    entry <=> root.song-entry;
                                    query: root.trimmed(root.song-entry);
                                    suggestions: self.query == "" ? [] : root.filter-library(root.all-library, self.query, "");
                                    blindbox-tags: root.blindbox-tags;
                                    enqueue(id, title) => { return root.queue-song(id, title); }
                                    add-blindbox(tag) => { return root.add-blindbox-requested(tag); }
                                    move-song(id, position) => { root.move-queue-requested(id, position); }
                                    rename(id, title) => { root.rename-queue-title = title; root.rename-queue-id = id; }
                                    suspend(id) => { root.suspend-queue-requested(id); }
                                    resume(id) => { root.resume-queue-requested(id); }
                                    remove(id) => { root.remove-queue-requested(id); }
                                    clear => { root.confirm-action = "clear"; }
                                    show-history => { root.open-records(); }
                                    show-library => { root.tab = 3; }
                                    show-stats => { root.tab = 10; }
                                }
                            }
                            if root.tab == 0 : Rectangle {
                                width: clamp((parent.width - 16px) * 0.32, 258px, 420px);
                                background: DesignTokens.surface;
                                border-radius: 14px;
                                border-width: 1px;
                                border-color: DesignTokens.line;
                                clip: true;
                                VerticalLayout {
                                    padding: root.narrow ? 10px : 14px;
                                    spacing: 12px;
                                    HorizontalLayout {
                                        height: 34px;
                                        spacing: 4px;
                                        for caption[index] in ["待审核", "弹幕", "画面预览"] : ActionButton {
                                            label: index == 0 ? caption + " " + root.pending-count : caption;
                                            horizontal-stretch: 1;
                                            preferred-width: index == 0 ? 82px : index == 1 ? 46px : 68px;
                                            min-width: 0px;
                                            height: 34px;
                                            quiet: true;
                                            selected: root.dock-tab == index;
                                            clicked => { root.dock-tab = index; }
                                        }
                                    }
                                    if root.dock-tab == 0 : VerticalLayout {
                                        spacing: 10px;
                                        if root.pending-model.length == 0 : VerticalLayout {
                                            alignment: center;
                                            vertical-stretch: 1;
                                            spacing: 10px;
                                            Label {
                                                text: !root.accepting ? "已暂停接收点歌" : "暂无待审核点歌";
                                                font-size: 15px;
                                                font-weight: 600;
                                                horizontal-alignment: center;
                                            }
                                            Hint {
                                                horizontal-alignment: center;
                                                text: !root.accepting ? "开启接收后，观众可以继续点歌"
                                                    : !root.danmaku-connected ? root.danmaku-status-label
                                                    : !root.setting-review-enabled ? "符合规则的点歌会自动入队"
                                                    : "观众可发送「点歌 晴天」或「排一首 晴天」";
                                            }
                                            HorizontalLayout {
                                                alignment: center;
                                                ActionButton {
                                                    label: !root.accepting ? "恢复点歌" : !root.danmaku-connected ? "直播设置" : "点歌规则";
                                                    selected: true;
                                                    clicked => {
                                                        if !root.accepting { root.switches-requested(true, root.setting-review-enabled); }
                                                        else { root.tab = root.danmaku-connected ? 5 : 4; }
                                                    }
                                                }
                                            }
                                        }
                                        if root.pending-model.length > 0 : ScrollView {
                                            vertical-stretch: 1;
                                            min-height: 0px;
                                            horizontal-scrollbar-policy: always-off;
                                            content-width: self.visible-width;
                                            VerticalLayout {
                                                alignment: start;
                                                spacing: 10px;
                                                for request in root.pending-model : Rectangle {
                                                    border-radius: 10px;
                                                    border-width: 1px;
                                                    border-color: request.first ? #c7d5ff : DesignTokens.line;
                                                    background: request.first ? #f4f7ff : DesignTokens.surface;
                                                    VerticalLayout {
                                                        padding: 12px;
                                                        spacing: 8px;
                                                        HorizontalLayout {
                                                            height: 22px;
                                                            spacing: 6px;
                                                            SongTitle {
                                                                text: request.title == "" ? request.kind : request.title;
                                                                copyable: request.is-song && request.title != "";
                                                                horizontal-stretch: 1;
                                                                min-width: 0px;
                                                                font-size: 16px;
                                                                font-weight: 600;
                                                                overflow: elide;
                                                            }
                                                            if request.badge != "" : Label {
                                                                text: request.badge;
                                                                max-width: 94px;
                                                                color: DesignTokens.accent;
                                                                font-size: 12px;
                                                                overflow: elide;
                                                            }
                                                        }
                                                        HorizontalLayout {
                                                            height: 18px;
                                                            spacing: 8px;
                                                            Label {
                                                                text: request.nick;
                                                                color: DesignTokens.sub;
                                                                min-width: 0px;
                                                                horizontal-stretch: 1;
                                                                overflow: elide;
                                                            }
                                                            Hint { text: request.meta; wrap: no-wrap; overflow: elide; max-width: 116px; }
                                                        }
                                                        if request.flags != "" : Hint {
                                                            text: request.flags;
                                                            color: #a05602;
                                                            font-weight: 600;
                                                        }
                                                        HorizontalLayout {
                                                            spacing: 8px;
                                                            ActionButton {
                                                                label: "通过";
                                                                action-id: request.request-id;
                                                                primary: request.first;
                                                                selected: !request.first;
                                                                key-label: request.first && !root.hotkeys-disabled ? root.active-key-f6 : "";
                                                                horizontal-stretch: 1;
                                                                preferred-width: 0px;
                                                                accessible-label: "通过 " + request.nick + " 的 " + request.title;
                                                                clicked => { root.approve-requested(request.request-id); }
                                                            }
                                                            ActionButton {
                                                                label: "拒绝";
                                                                action-id: request.request-id;
                                                                key-label: request.first && !root.hotkeys-disabled ? root.active-key-f7 : "";
                                                                danger: true;
                                                                horizontal-stretch: 1;
                                                                preferred-width: 0px;
                                                                accessible-label: "拒绝 " + request.nick + " 的 " + request.title;
                                                                clicked => { root.reject-requested(request.request-id); }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                        HorizontalLayout {
                                            height: 30px;
                                            ActionButton {
                                                label: "点歌规则";
                                                quiet: true;
                                                compact: true;
                                                clicked => { root.tab = 5; }
                                            }
                                            Rectangle { horizontal-stretch: 1; }
                                            ActionButton {
                                                label: "全部审核";
                                                quiet: true;
                                                compact: true;
                                                clicked => { root.tab = 12; }
                                            }
                                        }
                                    }
                                    if root.dock-tab == 1 : VerticalLayout {
                                        spacing: 12px;
                                        event-list := ScrollView {
                                            property <string> expanded-event;
                                            vertical-stretch: 1;
                                            horizontal-scrollbar-policy: always-off;
                                            content-width: self.visible-width;
                                            VerticalLayout {
                                                alignment: start;
                                                spacing: 4px;
                                                if root.danmaku-event-model.length == 0 : Hint {
                                                    height: 72px;
                                                    text: root.requests-only ? "暂无点歌指令" : "暂无弹幕";
                                                    horizontal-alignment: center;
                                                }
                                                for event in root.danmaku-event-model : Rectangle {
                                                    property <string> event-key: event.time + "|" + event.meta + "|" + event.label + "|" + event.text + "|" + event.raw;
                                                    property <bool> expanded: event-list.expanded-event == self.event-key;
                                                    border-radius: 8px;
                                                    background: self.expanded || event.song-request ? DesignTokens.selected
                                                        : event-touch.has-hover ? DesignTokens.hover : transparent;
                                                    event-content := VerticalLayout {
                                                        property <bool> opened: parent.expanded;
                                                        padding: 10px;
                                                        spacing: 4px;
                                                        HorizontalLayout {
                                                            height: 18px;
                                                            spacing: 6px;
                                                            Label {
                                                                text: event.time;
                                                                font-size: 12px;
                                                                color: DesignTokens.muted;
                                                            }
                                                            Label {
                                                                horizontal-stretch: 1;
                                                                text: event.meta == "" ? event.label : event.meta;
                                                                color: event.song-request ? DesignTokens.accent : DesignTokens.sub;
                                                                font-size: 12px;
                                                                overflow: elide;
                                                            }
                                                            Label {
                                                                text: event-content.opened ? "收起" : "详情";
                                                                color: DesignTokens.sub;
                                                                font-size: 12px;
                                                            }
                                                        }
                                                        Label { text: event.text; wrap: word-wrap; }
                                                        if event-content.opened : VerticalLayout {
                                                            padding-top: 4px;
                                                            spacing: 6px;
                                                            for stage in [
                                                                { title: "原始事件", value: event.raw == "" ? event.text : event.raw },
                                                                { title: "识别结果", value: event.recognition != "" ? event.recognition : (event.song-request ? event.text : "普通弹幕") },
                                                                { title: "规则命中", value: event.rule-hit },
                                                                { title: "最终动作", value: event.final-action == "" ? event.decision : event.final-action }
                                                            ] : HorizontalLayout {
                                                                spacing: 8px;
                                                                Hint { width: 50px; text: stage.title; vertical-alignment: top; }
                                                                Hint {
                                                                    horizontal-stretch: 1;
                                                                    text: stage.value == "" ? "未记录" : stage.value;
                                                                    color: DesignTokens.ink;
                                                                    wrap: char-wrap;
                                                                }
                                                            }
                                                        }
                                                    }
                                                    event-touch := TouchArea {
                                                        mouse-cursor: pointer;
                                                        clicked => { event-list.expanded-event = parent.expanded ? "" : parent.event-key; }
                                                    }
                                                }
                                            }
                                        }
                                        ToggleField {
                                            controlled: true; label: "仅看点歌指令";
                                            checked: root.requests-only;
                                            toggled => {
                                                root.requests-only = !root.requests-only;
                                                event-list.expanded-event = "";
                                                event-list.content-y = 0px;
                                            }
                                        }
                                    }
                                    if root.dock-tab == 2 : VerticalLayout {
                                        spacing: 10px;
                                        DockPreview { vertical-stretch: 1; }
                                        ActionButton { label: "编辑叠层"; clicked => { root.tab = 7; } }
                                    }
                                }
                                if !root.overlay-hidden && (root.dock-tab == 2 || (root.dock-tab == 0 && root.pending-count == 0)) : result-card := Rectangle {
                                    x: 14px;
                                    width: parent.width - 28px;
                                    height: 66px;
                                    y: parent.height - self.height - (root.result-shown ? 65px : 52px);
                                    opacity: root.result-shown ? 1 : 0;
                                    animate y, opacity { duration: 240ms; easing: ease-out; }
                                    border-radius: 12px;
                                    border-width: 1px;
                                    border-color: self.tint.with-alpha(0.17);
                                    background: root.result-status == "success" ? #e6faf2 : root.result-status == "pending" ? #fff5e0 : #ffedf0;
                                    private property <color> tint: root.result-status == "success" ? #097458 : root.result-status == "pending" ? #8e5508 : #aa2944;
                                    VerticalLayout {
                                        padding: 10px;
                                        padding-left: 14px;
                                        padding-right: 14px;
                                        spacing: 3px;
                                        Label { text: root.result-caption; color: result-card.tint; font-weight: 700; overflow: elide; }
                                        Hint { text: root.result-detail; color: DesignTokens.ink; wrap: no-wrap; overflow: elide; }
                                    }
                                }
                            }
                        }
                    }
                    if root.tab == 12 : Rectangle {
                        vertical-stretch: 1; min-height: 0px; background: DesignTokens.surface; border-radius: 16px;
                        VerticalLayout {
                            padding: 20px; spacing: 16px;
                            HorizontalLayout {
                                height: 36px; spacing: 12px;
                                SectionTitle { text: "待审核点歌  ·  " + root.pending-count; vertical-alignment: center; }
                                Hint { text: "按接收顺序排列"; horizontal-stretch: 1; }
                                ActionButton { label: "点歌规则"; quiet: true; clicked => { root.tab = 5; } }
                                ActionButton { label: "点歌记录"; clicked => { root.open-records(); } }
                            }
                            Rectangle {
                                height: 36px; background: DesignTokens.subtle; border-radius: 8px;
                                HorizontalLayout {
                                    padding-left: 16px; padding-right: 16px; spacing: 16px;
                                    Hint { text: "顺序"; width: 36px; }
                                    Hint { text: "歌曲 / 类型"; horizontal-stretch: 1; preferred-width: 0px; }
                                    Hint { text: "点歌观众 / 粉丝牌"; horizontal-stretch: 1; preferred-width: 0px; }
                                    Hint { text: "来源 / 规则提示"; horizontal-stretch: 1; preferred-width: 0px; }
                                    Hint { text: "审核操作"; horizontal-alignment: center; width: 184px; }
                                }
                            }
                            if root.pending-count == 0 : VerticalLayout {
                                vertical-stretch: 1; alignment: center; spacing: 8px;
                                SectionTitle { text: "没有待审核的点歌"; horizontal-alignment: center; }
                                Hint { text: !root.accepting ? "接收点歌已关闭，可在顶栏重新开启。" : root.setting-review-enabled ? "需要审核的请求会自动出现在这里。" : "审核已关闭，符合规则的点歌会直接入队。"; horizontal-alignment: center; }
                            }
                            if root.pending-count > 0 : ScrollView {
                                vertical-stretch: 1; min-height: 0px; horizontal-scrollbar-policy: always-off; content-width: self.visible-width;
                                VerticalLayout {
                                    alignment: start; spacing: 8px;
                                    for req[i] in root.pending-model : Rectangle {
                                        height: 80px; border-radius: 12px;
                                        background: i == 0 ? DesignTokens.selected : Math.mod(i, 2) == 1 ? DesignTokens.subtle : transparent;
                                        HorizontalLayout {
                                            padding-left: 16px; padding-right: 16px; spacing: 16px;
                                            Label { width: 36px; text: i < 9 ? "0" + (i + 1) : "" + (i + 1); color: i == 0 ? DesignTokens.accent : DesignTokens.sub; }
                                            VerticalLayout {
                                                horizontal-stretch: 1; preferred-width: 0px; min-width: 0px; spacing: 6px; alignment: center;
                                                SongTitle {
                                                    text: req.title;
                                                    copyable: req.is-song;
                                                    font-size: 14px;
                                                    tint: i == 0 ? DesignTokens.accent : DesignTokens.ink;
                                                }
                                                Hint { text: req.kind; }
                                            }
                                            VerticalLayout {
                                                horizontal-stretch: 1; preferred-width: 0px; min-width: 0px; spacing: 6px; alignment: center;
                                                Label { text: req.nick; overflow: elide; }
                                                Hint { text: req.badge == "" ? "未显示粉丝牌" : req.badge; wrap: no-wrap; overflow: elide; }
                                            }
                                            VerticalLayout {
                                                horizontal-stretch: 1; preferred-width: 0px; min-width: 0px; spacing: 6px; alignment: center;
                                                Label { text: req.meta; overflow: elide; }
                                                Hint { text: req.flags == "" ? "待人工审核" : req.flags; color: req.flags == "" ? DesignTokens.muted : #b45309; }
                                            }
                                            VerticalLayout {
                                                width: 184px; alignment: center;
                                                HorizontalLayout {
                                                    spacing: 8px;
                                                    ActionButton {
                                                        width: 88px;
                                                        label: "通过";
                                                        action-id: req.request-id;
                                                        primary: i == 0;
                                                        selected: i != 0;
                                                        key-label: i == 0 && !root.hotkeys-disabled ? root.active-key-f6 : "";
                                                        clicked => { root.approve-requested(req.request-id); }
                                                    }
                                                    ActionButton {
                                                        width: 88px;
                                                        label: "拒绝";
                                                        action-id: req.request-id;
                                                        danger: true;
                                                        key-label: i == 0 && !root.hotkeys-disabled ? root.active-key-f7 : "";
                                                        clicked => { root.reject-requested(req.request-id); }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if root.tab == 9 : Rectangle {
                        vertical-stretch: 1; min-height: 0px; background: DesignTokens.surface; border-radius: 16px;
                        VerticalLayout {
                            padding: 20px; spacing: 16px;
                            HorizontalLayout {
                                height: 36px; spacing: 12px;
                                SectionTitle { text: "弹幕记录  ·  " + root.danmaku-event-model.length; vertical-alignment: center; }
                                Hint { text: root.danmaku-status-label; horizontal-stretch: 1; overflow: elide; wrap: no-wrap; }
                                ToggleField { width: 128px; label: "仅看点歌指令"; checked <=> root.requests-only; toggled => { full-events.content-y = 0px; } }
                                ActionButton { label: "待审核  " + root.pending-count; clicked => { root.tab = 12; } }
                            }
                            Rectangle {
                                height: 36px; border-radius: 8px; background: DesignTokens.subtle;
                                HorizontalLayout { padding-left: 16px; padding-right: 16px; spacing: 16px;
                                    for stage in ["原始事件", "识别结果", "规则命中", "最终动作"] : Hint {
                                        text: stage; color: DesignTokens.sub; preferred-width: 0px; horizontal-stretch: stage == "原始事件" ? 4 : 3;
                                    }
                                }
                            }
                            if root.danmaku-event-model.length == 0 : Hint { text: root.requests-only ? "暂无点歌指令" : "收到弹幕后，将在这里展示处理过程。"; vertical-stretch: 1; horizontal-alignment: center; }
                            full-events := ScrollView {
                                visible: root.danmaku-event-model.length > 0; vertical-stretch: root.danmaku-event-model.length > 0 ? 1 : 0;
                                min-height: 0px; horizontal-scrollbar-policy: always-off; content-width: self.visible-width;
                                VerticalLayout {
                                    alignment: start; spacing: 8px;
                                    for ev in root.danmaku-event-model : Rectangle {
                                        border-radius: 12px; background: ev.song-request ? DesignTokens.selected : DesignTokens.subtle;
                                        HorizontalLayout {
                                            padding: 16px; spacing: 16px;
                                            VerticalLayout {
                                                preferred-width: 0px; min-width: 0px; horizontal-stretch: 4; alignment: start; spacing: 8px;
                                                Hint { text: ev.time + "  ·  " + ev.label; color: ev.song-request ? DesignTokens.accent : DesignTokens.sub; }
                                                Label { text: ev.raw == "" ? ev.text : ev.raw; wrap: char-wrap; font-weight: 600; }
                                                Hint { text: ev.meta; wrap: char-wrap; }
                                            }
                                            for value[j] in [ev.recognition, ev.rule-hit, ev.final-action == "" ? ev.decision : ev.final-action] : Label {
                                                text: value == "" ? "未记录" : value; preferred-width: 0px; min-width: 0px; horizontal-stretch: 3;
                                                vertical-alignment: center; wrap: char-wrap; color: j == 2 && ev.song-request ? DesignTokens.accent : DesignTokens.sub;
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if root.tab == 7 : OverlayEditor { vertical-stretch: 1; }
                    if root.tab == 1 : Rectangle {
                        background: white; border-radius: 16px;
                        vertical-stretch: 1;
                        min-height: 0px;
                        VerticalLayout { padding: 20px; spacing: 16px;

                            HorizontalLayout {
                                height: 36px;
                                spacing: 8px;
                                SectionTitle {
                                    text: "点歌处理记录";
                                    vertical-alignment: center;
                                    horizontal-stretch: 1;
                                }
                                ActionButton {
                                    label: root.records-origin == 2 ? "返回队列" : root.records-origin == 12 ? "返回审核" : "返回导播台";
                                    quiet: true;
                                    clicked => { root.tab = root.records-origin; }
                                }
                                ActionButton {
                                    label: "去审核";
                                    primary: root.workflow-pending-count > 0;
                                    clicked => {
                                        root.tab = 12;
                                    }
                                }
                            }

                            Rectangle {
                                height: 36px;
                                background: DesignTokens.subtle;
                                border-radius: 12px;
                                HorizontalLayout {
                                    padding: 4px;
                                    spacing: 4px;
                                    for filter in [
                                        { value: "all", caption: "全部" },
                                        { value: "pending", caption: "待处理 " + root.workflow-pending-count },
                                        { value: "accepted", caption: "已入队 " + root.workflow-accepted-count },
                                        { value: "playing", caption: "播放中 " + root.workflow-playing-count },
                                        { value: "completed", caption: "已完成 " + root.workflow-completed-count },
                                        { value: "failed", caption: "失败 " + root.workflow-failed-count },
                                        { value: "skipped", caption: "已跳过 " + root.workflow-skipped-count },
                                    ] : Rectangle {
                                        horizontal-stretch: 1;
                                        border-radius: 8px;
                                        background: root.workflow-filter == filter.value ? DesignTokens.surface
                                            : filter-touch.has-hover ? DesignTokens.hover : transparent;
                                        accessible-role: button;
                                        accessible-label: filter.caption;
                                        accessible-action-default => { filter-touch.clicked(); }
                                        Label {
                                            text: filter.caption;
                                            color: root.workflow-filter == filter.value ? DesignTokens.ink : DesignTokens.sub;
                                            font-weight: root.workflow-filter == filter.value ? 600 : 400;
                                            horizontal-alignment: center;
                                            overflow: elide;
                                        }
                                        filter-touch := TouchArea {
                                            mouse-cursor: pointer;
                                            clicked => {
                                                root.workflow-filter = filter.value;
                                                history-list.content-y = 0px;
                                            }
                                        }
                                    }
                                }
                            }

                            if root.workflow-model.length == 0 : Hint {
                                text: root.workflow-filter == "all" ? "收到点歌请求后，处理记录会显示在这里。"
                                    : "该状态暂无记录，选择“全部”查看所有记录。";
                                horizontal-alignment: center;
                                height: 80px;
                            }
                            history-list := ScrollView {
                                content-width: self.visible-width;
                                vertical-stretch: 1;
                                min-height: 0px;
                                horizontal-scrollbar-policy: always-off;
                                VerticalLayout {
                                    width: history-list.visible-width;
                                    alignment: start;
                                    spacing: 4px;
                                    for item in root.workflow-model : Rectangle {
                                        height: 60px;
                                        border-radius: 8px;
                                        background: item.current ? DesignTokens.selected
                                            : history-hover.has-hover ? DesignTokens.hover : DesignTokens.surface;
                                        history-hover := TouchArea { }
                                        HorizontalLayout {
                                            padding-left: 12px;
                                            padding-right: 12px;
                                            spacing: 16px;
                                            VerticalLayout {
                                                horizontal-stretch: 1;
                                                min-width: 0px;
                                                alignment: center;
                                                spacing: 4px;
                                                SongTitle {
                                                    text: item.title;
                                                    copyable: item.has-title;
                                                    font-weight: item.current ? 600 : 500;
                                                    tint: item.current ? DesignTokens.accent : DesignTokens.ink;
                                                    overflow: elide;
                                                }
                                                Hint {
                                                    text: (item.nick != "" ? item.nick + " · " : "") + item.source + " · " + item.requested;
                                                    wrap: no-wrap;
                                                    overflow: elide;
                                                }
                                            }
                                            VerticalLayout {
                                                width: parent.width * 0.36;
                                                alignment: center;
                                                spacing: 4px;
                                                Label {
                                                    text: item.status;
                                                    color: item.status-key == "playing" ? DesignTokens.live
                                                        : item.status-key == "failed" ? #b91c1c
                                                        : item.status-key == "pending" || item.status-key == "accepted" || item.status-key == "paused"
                                                            ? DesignTokens.accent : DesignTokens.sub;
                                                    font-weight: 600;
                                                    horizontal-alignment: right;
                                                    overflow: elide;
                                                }
                                                Hint {
                                                    text: item.reason == "" ? item.updated : item.reason;
                                                    horizontal-alignment: right;
                                                    wrap: no-wrap;
                                                    overflow: elide;
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if root.tab == 3 : Rectangle {
                        vertical-stretch: 1;
                        background: DesignTokens.surface;
                        border-radius: 16px;
                        VerticalLayout {
                            padding: 20px;
                            spacing: 16px;
                            HorizontalLayout {
                                spacing: 10px;
                                height: 36px;
                                TextField {
                                    width: min(280px, parent.width * 0.29);
                                    text <=> root.library-query;
                                    search: true;
                                    placeholder: "搜索歌名、歌手或别名";
                                }
                                ScrollView {
                                    min-width: 0px;
                                    horizontal-stretch: 1;
                                    vertical-scrollbar-policy: always-off;
                                    HorizontalLayout {
                                        alignment: start;
                                        spacing: 6px;
                                        ActionButton {
                                            label: "全部";
                                            width: 56px;
                                            selected: root.library-tag == "" || root.library-tag == "全部";
                                            quiet: !self.selected;
                                            clicked => { root.library-tag = ""; }
                                        }
                                        for tag in root.library-tag-options : Rectangle {
                                            width: tag == "" || tag == "全部" ? 0px : max(56px, tag-label.preferred-width + 24px);
                                            height: 36px;
                                            clip: true;
                                            border-radius: 18px;
                                            background: root.library-tag == tag ? DesignTokens.selected
                                                : tag-touch.has-hover ? DesignTokens.hover : DesignTokens.subtle;
                                            tag-label := Text {
                                                text: tag;
                                                font-size: 13px;
                                                color: root.library-tag == tag ? DesignTokens.accent : DesignTokens.sub;
                                                horizontal-alignment: center;
                                                vertical-alignment: center;
                                            }
                                            tag-touch := TouchArea {
                                                mouse-cursor: pointer;
                                                clicked => { root.library-tag = tag; }
                                            }
                                        }
                                    }
                                }
                                ActionButton {
                                    width: 108px;
                                    label: "+ 添加曲目";
                                    primary: true;
                                    clicked => {
                                        root.reset-library-form-requested();
                                        root.library-dialog = "edit";
                                    }
                                }
                                ActionButton {
                                    width: 92px;
                                    label: "批量导入";
                                    clicked => { root.library-dialog = "import"; }
                                }
                            }

                            VerticalLayout {
                                vertical-stretch: 1;
                                Rectangle {
                                    height: 36px;
                                    background: DesignTokens.subtle;
                                    border-radius: 8px;
                                    HorizontalLayout {
                                        x: 0px;
                                        width: library-scroll.visible-width;
                                        padding-left: 12px;
                                        padding-right: 12px;
                                        spacing: 12px;
                                        Hint { text: "歌名"; width: parent.width * 0.19; vertical-alignment: center; }
                                        Hint { text: "歌手"; width: parent.width * 0.13; vertical-alignment: center; }
                                        Hint { text: "标签"; horizontal-stretch: 1; vertical-alignment: center; }
                                        Hint { text: "时长"; width: 54px; vertical-alignment: center; }
                                        Hint { text: "已唱次数"; width: 58px; vertical-alignment: center; }
                                        Hint { text: "操作"; width: 188px; vertical-alignment: center; horizontal-alignment: center; }
                                    }
                                }
                                library-scroll := ScrollView {
                                    vertical-stretch: 1;
                                    min-height: 0px;
                                    horizontal-scrollbar-policy: always-off;
                                    VerticalLayout {
                                        width: library-scroll.visible-width;
                                        alignment: start;
                                        if root.library-model.length == 0 : Hint {
                                            height: 100px;
                                            vertical-alignment: center;
                                            horizontal-alignment: center;
                                            text: root.library-count == 0 ? "曲库为空，添加曲目或批量导入歌曲" : "没有匹配的曲目";
                                        }
                                        for song in root.library-model : Rectangle {
                                            height: 54px;
                                            border-radius: 8px;
                                            background: song.selected ? DesignTokens.selected
                                                : library-row-touch.has-hover ? DesignTokens.hover : DesignTokens.surface;
                                            library-row-touch := TouchArea {
                                                double-clicked => {
                                                    root.edit-library-requested(song.id);
                                                    root.library-dialog = "edit";
                                                }
                                            }
                                            HorizontalLayout {
                                                padding-left: 12px;
                                                padding-right: 12px;
                                                spacing: 12px;
                                                VerticalLayout {
                                                    width: parent.width * 0.19;
                                                    alignment: center;
                                                    spacing: 2px;
                                                    SongTitle { text: song.title; }
                                                    if song.aliases != "" : Hint { text: song.aliases; overflow: elide; wrap: no-wrap; }
                                                }
                                                Label {
                                                    width: parent.width * 0.13;
                                                    text: song.artist == "" ? "—" : song.artist;
                                                    vertical-alignment: center;
                                                    overflow: elide;
                                                }
                                                Label {
                                                    horizontal-stretch: 1;
                                                    min-width: 0px;
                                                    text: song.tags;
                                                    color: DesignTokens.sub;
                                                    vertical-alignment: center;
                                                    overflow: elide;
                                                }
                                                Label {
                                                    width: 54px;
                                                    text: song.duration == "" ? "—" : song.duration;
                                                    font-family: "Consolas";
                                                    vertical-alignment: center;
                                                    overflow: elide;
                                                }
                                                Label {
                                                    width: 58px;
                                                    text: song.sung == "" ? "0" : song.sung;
                                                    vertical-alignment: center;
                                                    overflow: elide;
                                                }
                                                HorizontalLayout {
                                                    width: 188px;
                                                    padding-top: 13px;
                                                    padding-bottom: 13px;
                                                    spacing: 4px;
                                                    ActionButton {
                                                        width: 80px;
                                                        label: "加入队列";
                                                        action-id: song.id;
                                                        compact: true;
                                                        clicked => { root.queue-song(song.id, song.title); }
                                                    }
                                                    ActionButton {
                                                        label: "编辑";
                                                        compact: true;
                                                        quiet: true;
                                                        clicked => {
                                                            root.edit-library-requested(song.id);
                                                            root.library-dialog = "edit";
                                                        }
                                                    }
                                                    ActionButton {
                                                        label: "删除";
                                                        compact: true;
                                                        danger: true;
                                                        clicked => {
                                                            root.library-delete-id = song.id;
                                                            root.library-delete-title = song.title;
                                                            root.library-dialog = "delete";
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if root.tab == 10 || root.tab == 11 || root.tab == 13 : VerticalLayout {
                        vertical-stretch: 1;
                        min-height: 0px;
                        spacing: 16px;

                        if root.tab != 11 : HorizontalLayout {
                            height: 100px;
                            spacing: 16px;
                            for metric in [
                                { caption: "本周点歌", amount: root.stats-weekly-requests },
                                { caption: "本周已唱", amount: root.stats-weekly-sung },
                                { caption: "累计场次", amount: root.stats-session-count },
                                { caption: "曲库曲目", amount: "" + root.library-count },
                            ] : Rectangle {
                                width: (parent.width - 48px) / 4;
                                background: DesignTokens.surface;
                                border-radius: 12px;
                                VerticalLayout {
                                    padding: 20px;
                                    spacing: 4px;
                                    Hint { text: metric.caption; color: DesignTokens.sub; }
                                    Text {
                                        text: metric.amount;
                                        font-family: "Inter";
                                        font-size: 30px;
                                        font-weight: 700;
                                        color: DesignTokens.ink;
                                        vertical-alignment: center;
                                        overflow: elide;
                                    }
                                }
                            }
                        }

                        if root.tab != 11 : Card {
                            HorizontalLayout {
                                spacing: 12px;
                                SectionTitle { text: "本场复盘"; }
                                Hint {
                                    horizontal-stretch: 1;
                                    text: root.stats-week-label + (root.stats-week-range == "" ? "" : " · " + root.stats-week-range);
                                    wrap: no-wrap;
                                    overflow: elide;
                                }
                                Hint { text: "累计点歌 " + root.stats-total-requests-text + " 次 · 已唱 " + root.stats-total-sung + " 首"; }
                            }
                            HorizontalLayout {
                                for item in [
                                    { caption: "总请求", amount: root.stats-review-total },
                                    { caption: "已完成", amount: root.stats-review-completed },
                                    { caption: "未结束", amount: root.stats-review-open },
                                    { caption: "拒绝", amount: root.stats-review-rejected },
                                    { caption: "失败", amount: root.stats-review-failed },
                                    { caption: "跳过", amount: root.stats-review-skipped },
                                    { caption: "终态完成率", amount: root.stats-review-completion },
                                ] : VerticalLayout {
                                    width: parent.width / 7;
                                    spacing: 3px;
                                    Hint { text: item.caption; }
                                    Label { text: item.amount; font-weight: 600; font-size: 16px; }
                                }
                            }
                        }

                        HorizontalLayout {
                            vertical-stretch: 1;
                            min-height: 0px;
                            spacing: 16px;
                            if root.tab != 11 : Rectangle {
                                width: root.tab == 13 ? parent.width : (parent.width - 16px) * 0.46;
                                background: DesignTokens.surface;
                                border-radius: 12px;
                                VerticalLayout {
                                    padding: 20px;
                                    spacing: 12px;
                                    HorizontalLayout {
                                        SectionTitle {
                                            text: root.stats-ranking == 2 ? "观众点歌排行" : "热门曲目排行";
                                            horizontal-stretch: 1;
                                        }
                                        Hint { text: root.stats-ranking == 2 ? root.stats-fans-model.length + " 人" : root.stats-ranked-songs.length + " 首"; }
                                    }
                                    HorizontalLayout {
                                        spacing: 6px;
                                        for category[i] in ["本周歌曲", "累计歌曲", "累计观众"] : ActionButton {
                                            label: category;
                                            compact: true;
                                            selected: root.stats-ranking == i;
                                            horizontal-stretch: 1;
                                            clicked => { root.stats-ranking = i; }
                                        }
                                    }
                                    if root.stats-ranking != 2 : ScrollView {
                                        vertical-stretch: 1;
                                        min-height: 0px;
                                        VerticalLayout {
                                            alignment: start;
                                            if root.stats-ranked-songs.length == 0 : Hint {
                                                text: root.stats-ranking == 0 ? "本周暂无点歌记录" : "暂无点歌记录";
                                                height: 72px;
                                                horizontal-alignment: center;
                                            }
                                            for song in root.stats-ranked-songs : VerticalLayout {
                                                height: 58px;
                                                alignment: center;
                                                spacing: 5px;
                                                HorizontalLayout {
                                                    spacing: 8px;
                                                    Hint { text: song.index; width: 28px; }
                                                    SongTitle {
                                                        text: song.title;
                                                        font-weight: song.accent ? 600 : 400;
                                                        horizontal-stretch: 1;
                                                        overflow: elide;
                                                        min-width: 0px;
                                                    }
                                                    Label { text: song.value; font-weight: 600; }
                                                }
                                                HorizontalLayout {
                                                    padding-left: 36px;
                                                    spacing: 12px;
                                                    Rectangle {
                                                        height: 6px;
                                                        horizontal-stretch: 1;
                                                        border-radius: 3px;
                                                        background: #ECEEF2;
                                                        Rectangle {
                                                            width: parent.width * song.ratio;
                                                            height: 100%;
                                                            background: DesignTokens.accent;
                                                            border-radius: 3px;
                                                        }
                                                    }
                                                    Hint { text: song.meta; }
                                                }
                                            }
                                        }
                                    }
                                    if root.stats-ranking == 2 : ScrollView {
                                        vertical-stretch: 1;
                                        min-height: 0px;
                                        VerticalLayout {
                                            alignment: start;
                                            if root.stats-fans-model.length == 0 : Hint {
                                                text: "暂无观众点歌记录";
                                                height: 72px;
                                                horizontal-alignment: center;
                                            }
                                            for fan in root.stats-fans-model : HorizontalLayout {
                                                height: 58px;
                                                spacing: 8px;
                                                Hint { text: fan.index; width: 28px; }
                                                VerticalLayout {
                                                    horizontal-stretch: 1;
                                                    alignment: center;
                                                    spacing: 4px;
                                                    Label { text: fan.nick; overflow: elide; min-width: 0px; font-weight: fan.accent ? 600 : 400; }
                                                    Hint { text: fan.meta; }
                                                }
                                                Label { text: fan.value; }
                                            }
                                        }
                                    }
                                }
                            }

                            if root.tab != 13 : Rectangle {
                                horizontal-stretch: 1;
                                background: DesignTokens.surface;
                                border-radius: 12px;
                                VerticalLayout {
                                    padding: 20px;
                                    spacing: 12px;
                                    HorizontalLayout {
                                        spacing: 8px;
                                        SectionTitle { text: "历史场次"; vertical-alignment: center; }
                                        Hint { text: root.session-count + " 场"; horizontal-stretch: 1; }
                                        ActionButton {
                                            label: "新建场次";
                                            width: 96px;
                                            primary: true;
                                            clicked => {
                                                root.clear-session-confirmation();
                                                root.confirm-session-action = "new";
                                            }
                                        }
                                    }
                                    ScrollView {
                                        vertical-stretch: 1;
                                        min-height: 0px;
                                        VerticalLayout {
                                            alignment: start;
                                            spacing: 8px;
                                            if root.session-model.length == 0 : Hint {
                                                text: "暂无直播场次";
                                                height: 72px;
                                                horizontal-alignment: center;
                                            }
                                            for session in root.session-model : Rectangle {
                                                height: 110px;
                                                border-radius: 8px;
                                                background: session.current ? DesignTokens.selected : DesignTokens.subtle;
                                                VerticalLayout {
                                                    padding: 12px;
                                                    spacing: 5px;
                                                    HorizontalLayout {
                                                        spacing: 8px;
                                                        Label {
                                                            text: session.id;
                                                            font-weight: 600;
                                                            color: session-info.empty-session ? DesignTokens.muted : DesignTokens.ink;
                                                            horizontal-stretch: 1;
                                                            overflow: elide;
                                                        }
                                                        Hint { text: session.status; color: session.current ? DesignTokens.accent : DesignTokens.sub; }
                                                    }
                                                    session-info := Label {
                                                        property <bool> empty-session: !session.current && session.summary.starts-with("已唱 0 首");
                                                        text: session.current ? "已唱 " + root.sung-count + " 首 · 直播 " + root.wall-text + " · 纯唱 " + root.total-text : session.summary;
                                                        color: self.empty-session ? DesignTokens.muted : DesignTokens.sub;
                                                        overflow: elide;
                                                    }
                                                    HorizontalLayout {
                                                        spacing: 4px;
                                                        Hint { text: session.created; horizontal-stretch: 1; wrap: no-wrap; overflow: elide; }
                                                        ActionButton {
                                                            label: "导出";
                                                            compact: true;
                                                            quiet: true;
                                                            width: 48px;
                                                            clicked => { root.export-session-requested(session.id); }
                                                        }
                                                        if session.can-restore && !session.current : ActionButton {
                                                            label: "复制并恢复";
                                                            compact: true;
                                                            width: 88px;
                                                            clicked => {
                                                                root.confirm-session-id = session.id;
                                                                root.confirm-session-summary = session.summary;
                                                                root.confirm-session-action = "restore";
                                                            }
                                                        }
                                                        ActionButton {
                                                            label: "删除";
                                                            compact: true;
                                                            danger: true;
                                                            width: 48px;
                                                            enabled: session.can-delete && !session.current;
                                                            clicked => {
                                                                root.confirm-session-id = session.id;
                                                                root.confirm-session-summary = session.summary;
                                                                root.confirm-session-action = "delete";
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if root.tab == 4 || root.tab == 5 || root.tab == 6 || root.tab == 8 : VerticalLayout {
                        vertical-stretch: 1;
                        spacing: 16px;
                        HorizontalLayout {
                            height: 36px;
                            spacing: 4px;
                            alignment: start;
                            for title[i] in ["直播与连接", "点歌规则", "快捷键"] : ActionButton {
                                width: 112px;
                                label: title;
                                selected: root.tab == i + 4;
                                quiet: !self.selected;
                                clicked => { root.tab = i + 4; }
                            }
                        }

                        if root.tab == 4 || root.tab == 8 : ScrollView {
                            vertical-stretch: 1;
                            min-height: 0px;
                            VerticalLayout {
                                alignment: start;
                                spacing: 16px;
                                if root.tab == 4 : Card {
                                    SectionTitle { text: "直播间"; }
                                    HorizontalLayout {
                                        spacing: 16px;
                                        Label { text: "房间号"; width: 88px; }
                                        VerticalLayout {
                                            horizontal-stretch: 1;
                                            min-width: 0px;
                                            spacing: 4px;
                                            TextField {
                                                horizontal-stretch: 1;
                                                placeholder: "例如 25273989581 或直播间链接";
                                                text <=> root.setting-room-id;
                                                edited => {
                                                    root.live-dirty = true;
                                                    root.schedule-save();
                                                }
                                            }
                                            Hint { text: "建议填写网页房间号或直播间链接；19 位内部 room ID 仅当前场次有效"; wrap: word-wrap; }
                                        }
                                    }
                                    HorizontalLayout {
                                        spacing: 16px;
                                        Label { text: "弹幕 SDK"; width: 88px; }
                                        VerticalLayout {
                                            horizontal-stretch: 1;
                                            min-width: 0px;
                                            spacing: 4px;
                                            Label { text: root.danmaku-status-label; font-weight: 600; }
                                            Hint { text: root.danmaku-status-detail; wrap: word-wrap; }
                                        }
                                        ActionButton {
                                            width: 96px;
                                            label: "重新连接";
                                            clicked => { root.reconnect-requested(); }
                                        }
                                    }
                                    ToggleField {
                                        label: "检测到开播时自动开始新场次";
                                        checked <=> root.setting-auto-start;
                                        toggled => {
                                            root.live-dirty = true;
                                            root.schedule-save();
                                        }
                                    }
                                }
                                if root.tab == 4 : LyricsSettingsCard { }
                                if root.tab == 4 : Card {
                                    HorizontalLayout {
                                        spacing: 16px;
                                        SectionTitle { text: "本地数据"; vertical-alignment: center; }
                                        Rectangle { horizontal-stretch: 1; }
                                        ActionButton {
                                            label: "打开数据目录";
                                            width: 128px;
                                            clicked => { root.open-data-requested(); }
                                        }
                                    }
                                }
                                if root.tab == 8 && root.update-phase != "disabled" : Card {
                                    HorizontalLayout {
                                        spacing: 10px;
                                        SectionTitle { text: "版本更新"; vertical-alignment: center; }
                                        Hint { text: "当前版本  v" + root.app-version; }
                                        Rectangle { horizontal-stretch: 1; }
                                        ActionButton {
                                            label: "发行说明";
                                            quiet: true;
                                            clicked => { root.open-release(); }
                                        }
                                        ActionButton {
                                            primary: true;
                                            label: root.update-phase == "checking" ? "正在检查…"
                                                : root.update-phase == "downloading" ? "下载中 " + root.update-progress + "%"
                                                : root.update-phase == "installing" ? "正在安装…"
                                                : root.update-phase == "available" ? "下载 v" + root.update-version
                                                : root.update-phase == "ready" ? "重启并更新"
                                                : root.update-phase == "error" ? "重新检查" : "检查更新";
                                            enabled: root.update-phase != "checking" && root.update-phase != "downloading"
                                                && root.update-phase != "installing" && !(root.update-phase == "ready" && root.is-live);
                                            clicked => {
                                                if root.update-phase == "available" { root.download-update(); }
                                                else if root.update-phase == "ready" { root.install-update(); }
                                                else { root.check-update(); }
                                            }
                                        }
                                    }
                                    if root.update-phase == "downloading" : Rectangle {
                                        height: 5px; border-radius: 3px; background: DesignTokens.line;
                                        Rectangle {
                                            x: 0px; width: parent.width * clamp(root.update-progress, 0, 100) / 100;
                                            border-radius: 3px; background: DesignTokens.accent;
                                            animate width { duration: 180ms; easing: ease-out; }
                                        }
                                    }
                                    Hint {
                                        text: root.update-phase == "ready" && root.is-live ? "更新已备好，请在结束直播后重启安装。"
                                            : root.update-message == "" ? "从 GitHub Releases 检查 Windows x64 稳定版" : root.update-message;
                                        color: root.update-phase == "error" ? DesignTokens.danger : DesignTokens.sub;
                                        wrap: word-wrap;
                                    }
                                }
                                if root.tab == 8 : Card {
                                    SectionTitle { text: "关于与许可"; }
                                    Label { text: "舟粥电台 · Windows 原生版" + (root.update-phase == "disabled" ? "  v" + root.app-version : ""); }
                                    Hint {
                                        text: "自有代码采用 MITNC-1.0（MIT + NO CLAUDE），旧版代码保留 MIT 许可。界面使用 Slint Royalty-free 2.0。完整声明见发行包 legal 和 assets/licenses 目录。";
                                        wrap: word-wrap;
                                    }
                                    AboutSlint { height: 112px; }
                                }
                            }
                        }

                        if root.tab == 5 : ScrollView {
                            vertical-stretch: 1;
                            min-height: 0px;
                            horizontal-scrollbar-policy: always-off;
                            content-width: self.visible-width;
                            VerticalLayout {
                                alignment: start;
                                spacing: 16px;
                                Card {
                                    HorizontalLayout {
                                        spacing: 16px;
                                        SectionTitle { text: "弹幕点歌"; }
                                        Hint {
                                            horizontal-stretch: 1;
                                            text: "点歌、排队、点一首、排一首、来一首、想听 ＋ 歌名";
                                        }
                                    }
                                    HorizontalLayout {
                                        spacing: 16px;
                                        trial := TextField {
                                            horizontal-stretch: 1;
                                            preferred-width: 0px;
                                            min-width: 0px;
                                            placeholder: "试一下弹幕，仅预览识别结果";
                                            search: true;
                                        }
                                        Label {
                                            horizontal-stretch: 1;
                                            preferred-width: 0px;
                                            min-width: 0px;
                                            overflow: elide;
                                            text: root.trimmed(trial.text) == "" ? "例如「点歌《晴天》」「排队 古风 盲盒」"
                                                : root.preview-danmaku(trial.text);
                                            color: root.trimmed(trial.text) == "" ? DesignTokens.sub : DesignTokens.accent;
                                        }
                                    }
                                }
                                Card {
                                    SectionTitle { text: "自动通过"; }
                                    HorizontalLayout {
                                        spacing: 16px;
                                        ToggleField {
                                            horizontal-stretch: 1;
                                            label: "自动通过符合条件的点歌";
                                            checked <=> root.setting-auto-approve-enabled;
                                            toggled => { root.settings-rules-edited(); }
                                        }
                                        ToggleField {
                                            horizontal-stretch: 1;
                                            label: "仅限粉丝团成员";
                                            checked <=> root.setting-fan-club-only;
                                            toggled => { root.settings-rules-edited(); }
                                        }
                                    }
                                    HorizontalLayout {
                                        spacing: 16px;
                                        Label { text: "自动通过等级"; }
                                        TextField {
                                            width: 104px;
                                            numeric: true;
                                            text <=> root.setting-auto-approve-level;
                                            edited => {
                                                if self.text.to-float() > 99 { root.setting-auto-approve-level = "99"; }
                                                if self.text.to-float() < 0 { root.setting-auto-approve-level = "0"; }
                                                root.settings-rules-edited();
                                            }
                                        }
                                        Hint { text: "0–99，默认 5"; horizontal-stretch: 1; }
                                    }
                                }
                                Card {
                                    SectionTitle { text: "队列与撤销"; }
                                    HorizontalLayout {
                                        spacing: 16px;
                                        VerticalLayout {
                                            horizontal-stretch: 1;
                                            spacing: 8px;
                                            Label { text: "队列上限（0 为不限）"; }
                                            TextField {
                                                numeric: true;
                                                text <=> root.setting-queue-max;
                                                edited => { root.settings-rules-edited(); }
                                            }
                                        }
                                        VerticalLayout {
                                            horizontal-stretch: 1;
                                            spacing: 8px;
                                            Label { text: "每位观众上限（0 为不限）"; }
                                            TextField {
                                                numeric: true;
                                                text <=> root.setting-per-user-max;
                                                edited => { root.settings-rules-edited(); }
                                            }
                                        }
                                        VerticalLayout {
                                            horizontal-stretch: 1;
                                            spacing: 8px;
                                            Label { text: "连续撤销次数（1–50）"; }
                                            TextField {
                                                numeric: true;
                                                text <=> root.setting-undo-levels;
                                                edited => { root.settings-rules-edited(); }
                                            }
                                        }
                                    }
                                    Label { text: "重复点歌策略"; }
                                    HorizontalLayout {
                                        spacing: 8px;
                                        for policy in [
                                            { title: "允许", value: "allow" },
                                            { title: "标记重复", value: "notify" },
                                            { title: "直接拒绝", value: "reject" }
                                        ] : ActionButton {
                                            horizontal-stretch: 1;
                                            label: policy.title;
                                            selected: root.setting-duplicate-policy == policy.value;
                                            clicked => {
                                                root.setting-duplicate-policy = policy.value;
                                                root.settings-rules-edited();
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        if root.tab == 6 : ScrollView {
                            vertical-stretch: 1;
                            min-height: 0px;
                            VerticalLayout {
                                alignment: start;
                                Card {
                                    HorizontalLayout {
                                        height: 36px;
                                        spacing: 12px;
                                        SectionTitle { text: "全局快捷键"; vertical-alignment: center; }
                                        Rectangle {
                                            horizontal-stretch: 1;
                                            recorder := FocusScope {
                                                enabled: root.recording-index >= 0;
                                                changed has-focus => {
                                                    if !self.has-focus { root.cancel-recording(); }
                                                }
                                                key-pressed(event) => {
                                                    if root.recording-index < 0 { return reject; }
                                                    if event.text == Key.Escape {
                                                        root.cancel-recording();
                                                    } else if event.modifiers.control || event.modifiers.alt
                                                            || event.modifiers.shift || event.modifiers.meta {
                                                        root.record-shortcut("");
                                                    } else {
                                                        root.record-shortcut(root.function-key-name(event.text));
                                                    }
                                                    return accept;
                                                }
                                            }
                                        }
                                        ActionButton {
                                            label: "恢复默认";
                                            width: 104px;
                                            clicked => { root.reset-shortcuts(); }
                                        }
                                    }
                                    Hint {
                                        text: root.recording-index >= 0 ? "按下 F1–F24 中的一个键，按 Esc 取消"
                                            : "点击右侧键位重新录制，支持 F1–F24。";
                                    }
                                    if root.hotkey-warning != "" || root.hotkeys-disabled : Hint {
                                        text: root.hotkeys-disabled ? "本次预览已停用全局快捷键，保存后将在正常启动时生效。" : root.hotkey-warning;
                                        color: DesignTokens.accent;
                                        wrap: word-wrap;
                                    }
                                    VerticalLayout {
                                        spacing: 4px;
                                        for action[i] in root.shortcut-labels : Rectangle {
                                            height: 48px;
                                            border-radius: 8px;
                                            background: root.recording-index == i ? DesignTokens.selected
                                                : mod(i, 2) == 0 ? DesignTokens.subtle : DesignTokens.surface;
                                            HorizontalLayout {
                                                padding-left: 12px;
                                                padding-right: 8px;
                                                padding-top: 6px;
                                                padding-bottom: 6px;
                                                spacing: 12px;
                                                Label { text: action; vertical-alignment: center; }
                                                Hint {
                                                    horizontal-stretch: 1;
                                                    horizontal-alignment: right;
                                                    text: root.recording-index == i ? root.recording-error : "";
                                                    color: DesignTokens.accent;
                                                }
                                                ActionButton {
                                                    width: 128px;
                                                    primary: root.recording-index == i;
                                                    label: root.recording-index == i ? "录制中 · 取消" : "重录";
                                                    key-label: root.recording-index == i ? "" : root.shortcut-values[i];
                                                    clicked => {
                                                        if root.recording-index == i {
                                                            root.cancel-recording();
                                                        } else {
                                                            root.begin-recording(i);
                                                            recorder.focus();
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        if root.confirm-action != "" : Rectangle {
            background: #11182766;
            TouchArea { scroll-event(event) => { return accept; } }
            FocusScope {
                init => { self.focus(); }
                key-pressed(event) => {
                    if event.text == Key.Escape { root.confirm-action = ""; }
                    return accept;
                }
            }
            Rectangle {
                width: 428px;
                height: confirmation.preferred-height;
                border-radius: 14px;
                background: DesignTokens.surface;
                confirmation := VerticalLayout {
                    padding: 24px;
                    spacing: 16px;
                    SectionTitle {
                        font-size: 17px;
                        text: root.confirm-action == "end" ? "结束直播？" : root.confirm-action == "clear" ? "清空点歌队列？" : "恢复上一场？";
                    }
                    Label {
                        wrap: word-wrap;
                        color: DesignTokens.sub;
                        text: root.confirm-action == "end" ? "停止直播计时并保存本场记录。"
                            : root.confirm-action == "clear"
                                ? (root.is-singing ? "将停止当前演唱，并移除" : "将移除") + root.waiting-count + " 首待唱歌曲"
                                    + (root.suspended-model.length == 0 ? "" : "和 " + root.suspended-model.length + " 首挂起歌曲") + "。待审核请求会保留。"
                            : "当前场次将归档，上一场记录将复制到新场次。";
                    }
                    HorizontalLayout {
                        height: 36px;
                        alignment: end;
                        spacing: 12px;
                        ActionButton { label: "取消"; key-label: "Esc"; clicked => { root.confirm-action = ""; } }
                        ActionButton {
                            label: root.confirm-action == "clear" ? "清空队列" : root.confirm-action == "end" ? "结束直播" : "恢复上一场";
                            primary: true;
                            danger: root.confirm-action != "restore";
                            enabled: root.confirm-action != "clear" || (!root.is-break && (root.waiting-count > 0 || root.suspended-model.length > 0));
                            clicked => {
                                if root.confirm-action == "end" { root.end-requested(); }
                                else if root.confirm-action == "clear" { root.clear-requested(); }
                                else { root.restore-requested(); }
                                root.confirm-action = "";
                            }
                        }
                    }
                }
            }
        }
        if root.confirm-session-action != "" : Rectangle {
            x: 0px;
            y: 0px;
            width: root.width;
            height: root.height;
            background: #0F172A55;
            TouchArea { clicked => { } }

            Rectangle {
                width: 460px;
                height: dialog-content.preferred-height;
                x: (parent.width - self.width) / 2;
                y: (parent.height - self.height) / 2;
                background: DesignTokens.surface;
                border-radius: 16px;
                drop-shadow-blur: 28px;
                drop-shadow-offset-y: 8px;
                drop-shadow-color: #0F172A22;
                dialog-content := VerticalLayout {
                    padding: 24px;
                    spacing: 16px;
                    SectionTitle {
                        font-size: 16px;
                        text: root.confirm-session-action == "delete" ? "删除直播场次"
                            : root.confirm-session-action == "restore" ? "恢复直播场次" : "新建直播场次";
                    }
                    if root.confirm-session-id != "" : VerticalLayout {
                        spacing: 4px;
                        Label { text: "场次 " + root.confirm-session-id; font-weight: 600; wrap: word-wrap; }
                        Hint { text: root.confirm-session-summary; }
                    }
                    Label {
                        wrap: word-wrap;
                        text: root.confirm-session-action == "delete"
                            ? "将永久删除该场次的全部事件与记录。删除后无法恢复，建议先导出备份。"
                            : root.confirm-session-action == "restore"
                            ? "将归档当前场次，并复制所选场次的记录作为新场次。原场次会保留在历史列表中。"
                            : "将归档当前场次，并创建一个新的空白场次。";
                    }
                    HorizontalLayout {
                        alignment: end;
                        spacing: 8px;
                        ActionButton {
                            label: "取消";
                            width: 80px;
                            clicked => { root.clear-session-confirmation(); }
                        }
                        ActionButton {
                            width: 100px;
                            label: root.confirm-session-action == "delete" ? "确认删除"
                                : root.confirm-session-action == "restore" ? "确认恢复" : "确认新建";
                            primary: root.confirm-session-action != "delete";
                            danger: root.confirm-session-action == "delete";
                            clicked => {
                                if root.confirm-session-action == "delete" {
                                    root.delete-session-requested(root.confirm-session-id);
                                } else if root.confirm-session-action == "restore" {
                                    root.restore-session-requested(root.confirm-session-id);
                                } else if root.confirm-session-action == "new" {
                                    root.new-session-requested();
                                }
                                root.clear-session-confirmation();
                            }
                        }
                    }
                }
            }
        }
        if root.tab == 3 && root.library-dialog != "" : Rectangle {
            x: 0px;
            y: 0px;
            width: root.width;
            height: root.height;
            background: #0f172a55;
            TouchArea { scroll-event(event) => { return accept; } }

            library-panel := Rectangle {
                private property <bool> deleting: root.library-dialog == "delete";
                private property <bool> importing: root.library-dialog == "import";
                private property <bool> submitted: false;
                width: min(parent.width - 48px, self.deleting ? 420px : 600px);
                height: min(parent.height - 32px, self.deleting ? 196px : self.importing ? 364px : 608px);
                x: (parent.width - self.width) / 2;
                y: (parent.height - self.height) / 2;
                background: DesignTokens.surface;
                border-radius: 20px;
                drop-shadow-color: #0f172a26;
                drop-shadow-blur: 32px;
                drop-shadow-offset-y: 12px;

                VerticalLayout {
                    padding: 24px;
                    spacing: 16px;
                    SectionTitle {
                        height: 24px;
                        text: root.library-dialog == "delete" ? "删除曲目"
                            : root.library-dialog == "import" ? "批量导入"
                            : root.library-song-id == "" ? "添加曲目" : "编辑曲目";
                    }
                    if root.library-dialog == "edit" : ScrollView {
                        vertical-stretch: 1;
                        min-height: 0px;
                        horizontal-scrollbar-policy: always-off;
                        VerticalLayout {
                            alignment: start;
                            spacing: 10px;
                            HorizontalLayout {
                                spacing: 12px;
                                Field { label: "歌名 *"; song-title: true; text <=> root.library-title; placeholder: "最多 " + SongNames.limit + " 字"; }
                                Field { label: "歌手"; text <=> root.library-artist; }
                                Field { width: 104px; label: "时长"; text <=> root.library-duration; placeholder: "03:45"; }
                            }
                            Field {
                                label: "语言 / 风格标签";
                                text <=> root.library-tags;
                                placeholder: "选择下方标签，或输入多个标签并用逗号分隔";
                            }
                            if root.library-tag-options.length > 0 : ScrollView {
                                height: 42px;
                                min-width: 0px;
                                vertical-scrollbar-policy: always-off;
                                HorizontalLayout {
                                    alignment: start;
                                    spacing: 6px;
                                    for tag in root.library-tag-options : ActionButton {
                                        visible: tag != "" && tag != "全部" && tag != "盲盒池";
                                        width: self.visible ? self.preferred-width + 10px : 0px;
                                        compact: true;
                                        label: tag;
                                        selected: root.library-has-tag(tag);
                                        clicked => { root.library-toggle-tag(tag); }
                                    }
                                }
                            }
                            Field { label: "点歌别名"; text <=> root.library-aliases; placeholder: "多个别名用逗号分隔"; }
                            HorizontalLayout {
                                spacing: 12px;
                                Field { label: "作词"; text <=> root.library-lyricist; }
                                Field { label: "作曲"; text <=> root.library-composer; }
                            }
                            Field { label: "演唱提示词"; text <=> root.library-cue; }
                            ToggleField { label: "允许进入盲盒池"; checked <=> root.library-blindbox; }
                        }
                    }
                    if root.library-dialog == "import" : VerticalLayout {
                        spacing: 10px;
                        Hint { text: "每行一首，歌名最多 " + SongNames.limit + " 字，格式为 歌名|标签1,标签2"; height: 20px; }
                        TextField {
                            multiline: true;
                            height: 194px;
                            text <=> root.bulk-import-text;
                            placeholder: "歌名|抒情,中文";
                        }
                    }
                    if root.library-dialog == "delete" : Label {
                        text: "确定从曲库删除《" + root.library-delete-title + "》吗？";
                        wrap: word-wrap;
                        overflow: elide;
                        min-height: 0px;
                        vertical-stretch: 1;
                    }
                    HorizontalLayout {
                        height: 36px;
                        spacing: 10px;
                        Hint {
                            text: library-panel.submitted && root.notice-error ? root.notice : "";
                            color: #b91c1c;
                            overflow: elide;
                            min-width: 0px;
                            horizontal-stretch: 1;
                        }
                        ActionButton {
                            label: "取消";
                            width: 78px;
                            clicked => { root.library-dialog = ""; }
                        }
                        ActionButton {
                            width: 100px;
                            label: library-panel.deleting ? "确认删除" : library-panel.importing ? "导入文本" : "保存曲目";
                            danger: library-panel.deleting;
                            primary: !library-panel.deleting;
                            enabled: library-panel.deleting ? root.library-delete-id != ""
                                : library-panel.importing ? root.trimmed(root.bulk-import-text) != ""
                                : SongNames.valid(root.library-title) || (root.library-song-id != "" && root.library-title == root.original-library-title);
                            clicked => {
                                library-panel.submitted = true;
                                if library-panel.deleting {
                                    root.delete-library-requested(root.library-delete-id);
                                    root.library-dialog = "";
                                } else if library-panel.importing {
                                    root.bulk-import-requested(root.bulk-import-text);
                                } else {
                                    root.save-library-requested();
                                }
                            }
                        }
                    }
                }
            }
        }
        if root.rename-queue-id != "" : Rectangle {
            x: 0;
            y: 0;
            width: root.width;
            height: root.height;
            background: #000000a8;

            TouchArea {
                clicked => { }
            }

            Rectangle {
                x: (parent.width - self.width) / 2;
                y: (parent.height - self.height) / 2;
                width: 480px;
                height: 232px;
                border-radius: DesignTokens.radius-xl;
                background: white;

                VerticalLayout {
                    padding: DesignTokens.space-5;
                    spacing: DesignTokens.space-3;

                    HorizontalLayout {
                        height: 30px;
                        SectionTitle { text: "修改歌曲名"; horizontal-stretch: 1; }
                        TitleCount { value: root.rename-queue-title; }
                    }
                    TextField {
                        text <=> root.rename-queue-title;
                        placeholder: "输入新的歌曲名";
                        autofocus: true;
                        key-pressed(event) => {
                            if event.text == Key.Escape {
                                root.rename-queue-id = "";
                                return accept;
                            }
                            return reject;
                        }
                        submitted => {
                            root.confirm-rename();
                        }
                    }
                    Hint {
                        text: SongNames.length(root.rename-queue-title) > SongNames.limit
                            ? "歌名最多 " + SongNames.limit + " 字，请缩短后保存"
                            : "只修改这条点歌，之后演唱和统计都会按新歌名记录。";
                        color: SongNames.length(root.rename-queue-title) > SongNames.limit ? DesignTokens.danger : DesignTokens.muted;
                    }
                    Rectangle { vertical-stretch: 1; }
                    HorizontalLayout {
                        spacing: DesignTokens.space-3;
                        alignment: end;
                        ActionButton {
                            label: "取消";
                            width: 92px;
                            clicked => { root.rename-queue-id = ""; }
                        }
                        ActionButton {
                            label: "保存";
                            width: 92px;
                            primary: true;
                            enabled: SongNames.valid(root.rename-queue-title);
                            clicked => { root.confirm-rename(); }
                        }
                    }
                }
            }
        }


        if root.notice != "" && !root.inline-notice : Rectangle {
            width: min(540px, max(216px, message.preferred-width + 40px)); height: 44px;
            x: root.width - self.width - 24px; y: root.height - self.height - 24px;
            background: root.notice-error ? #991b1b : #182235; border-radius: 12px;
            message := Text { width: parent.width - 32px; text: root.notice; overflow: elide; color: white; horizontal-alignment: center; }
            TouchArea { clicked => { root.notice = ""; } }
        }
    }
}
