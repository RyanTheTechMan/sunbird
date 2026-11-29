if (["windows", "macos", "linux"].includes(phoenix.platform)) {
  type Stream = Phoenix.LayoutTargets["call.focusedStream"];
  type Participant = Phoenix.LayoutTargets["call.focusedParticipant"];
  // Keep clearance above the expanded strip or the bottom call controls.
  // The collapsed Show Members button sits above the controls.
  const memberStripInset = 200;
  const callControlsInset = 72;
  const memberRow = {
    memberRowTopFromCallBottom: memberStripInset,
    memberRowAnimation: {
      collapsedTopFromCallBottom: 120,
      toggleOffsetFromRowTop: 8,
    },
  };
  let stream: Phoenix.LayoutRemover<Stream> | undefined;
  let participant: Phoenix.LayoutRemover<Participant> | undefined;
  let warned = false;

  const sync = () => {
    const { behindThumbnails: fullHeight } = settings;
    const streamRule: Stream = {
      relativeTo: "call",
      ...memberRow,
      ...(fullHeight
        ? {
            overlayBottomInset: callControlsInset,
            zoomControlsBottomInset: 0,
            avoidMemberOverlayOverlap: { gap: 8, nameWidth: 160 },
          }
        : {
            inset: { bottom: memberStripInset },
            whenMembersCollapsed: { relativeTo: "call", inset: { bottom: callControlsInset } },
          }),
    };
    if (stream) {
      stream.update(streamRule);
    } else {
      stream = phoenix.ui.layout?.set("call.focusedStream", streamRule);
    }

    if (fullHeight) {
      participant ??= phoenix.ui.layout?.set("call.focusedParticipant", {
        relativeTo: "call",
        inset: { bottom: callControlsInset },
        ...memberRow,
      });
    } else {
      participant?.();
      participant = undefined;
    }

    if (!stream && !warned) {
      warned = true;
      phoenix.log.warn("Call Fixes needs a Sunbird runtime with a compatible desktop layout adapter.");
    }
  };

  const settings = phoenix.settings.define({
    behindThumbnails: {
      type: "switch",
      title: "Use full call height",
      description: "Extend the stream behind member thumbnails and call controls. Turn off to keep it above the thumbnails or controls.",
      default: false,
      onChange: sync,
    },
  });

  sync();
}
