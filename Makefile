PREFIX ?= /usr/local
BINARY ?= target/release/tin

.PHONY: build install uninstall
build:
	cargo build --release --locked

install:
	install -Dm755 "$(BINARY)" "$(DESTDIR)$(PREFIX)/bin/tin-rdp"
	install -Dm644 assets/tin-rdp.desktop "$(DESTDIR)$(PREFIX)/share/applications/tin-rdp.desktop"
	install -Dm644 assets/tin-logo.svg "$(DESTDIR)$(PREFIX)/share/icons/hicolor/scalable/apps/tin-rdp.svg"
	@set -e; for tone in light dark; do \
		case $$tone in light) color=f2f5f9 ;; dark) color=111418 ;; esac; \
		sed "s/#808b99/#$$color/" assets/tin-logo.svg > "$(DESTDIR)$(PREFIX)/share/icons/hicolor/scalable/apps/tin-rdp-$$tone.svg"; \
		sed -e "/^Icon=/s/$$/-$$tone/" -e "/^StartupWMClass=/s/$$/-$$tone/" -e '/^Type=/a NoDisplay=true' assets/tin-rdp.desktop > "$(DESTDIR)$(PREFIX)/share/applications/tin-rdp-$$tone.desktop"; \
	done

uninstall:
	$(RM) "$(DESTDIR)$(PREFIX)/bin/tin-rdp"
	@set -e; for name in tin-rdp tin-rdp-light tin-rdp-dark; do \
		$(RM) "$(DESTDIR)$(PREFIX)/share/applications/$$name.desktop" \
			"$(DESTDIR)$(PREFIX)/share/icons/hicolor/scalable/apps/$$name.svg"; \
	done
