## Faster starts and corrections

- Rashy prepares the desktop snapshot and checks provider readiness while you begin speaking. It reuses recent successful checks for the same provider session.
- Short, clear commands can start early. Filler and incomplete requests give you time to finish. Context from visible apps helps correct misheard names.
- Compatible providers can stream individual actions. Rashy checks for duplicate actions and can interrupt a pending model turn or wait.
- Common controls such as scrolling, media playback, zoom and tab changes can run locally once the provider is ready. Actual response time still depends on speech recognition, provider startup and the active app.

## A quieter notch

- Compact mode uses monochrome animations for listening, speaking, thinking, acting and checking results. Click the notch to switch to the detailed view. Click again to return.
- A microphone icon shows whether listening is enabled. Toggle the mic with **Alt+Shift+Space** by default. Muting briefly shows a crossed-out mic and lets the current task continue.
- During an interruption, the latest partial transcript appears in light gray. Older words scroll out of view as you speak.
- Replies expand below the compact bar. **Hide** dismisses the current reply. A new reply opens the drawer again.
- **Hide notch** in **Settings → Controls** keeps the notch off screen. Shortcuts, the tray icon and **Esc** still work.
- **Close to tray** in the same place keeps Rashy running when you close its window. Right-clicking the tray icon now opens a menu with **Open** and **Quit**.
- Launching Rashy again shows the copy that is already running, including one hidden in the tray.
- **Stop** appears only during an active task. Stop or **Esc** cancels work. Background startup messages no longer cover active tasks or stay stuck when provider sessions start together.

## Desktop control

- **Dive Lens** pins the control beneath your pointer with **Alt+Shift+L** by default. Point at a button, use the shortcut and ask “What does this do?”
- Dense browser pages prioritize focused controls and text fields. Duplicate navigation elements take less space.
- Drawing tasks track shape bounds for connectors and layering. Paint and Excalidraw have additional guidance for fills and editable shapes. A blank canvas or failed verification should no longer count as success.
- Pointer-independent mode is optional in **Settings → Controls**. Some applications still require foreground interaction.

## When the connection drops

With network health monitoring enabled, Rashy checks connectivity every five seconds while offline. If a first request fails because the network is offline and no action has been dispatched, Rashy shows the attempt number and retries up to three times after 1, 2 and 4 seconds. Stop cancels the wait. These delays exclude provider and network response time.

Rashy does not restart a partially executed task automatically. Check the last result before continuing, especially after a message or submission. Sign-in, quota and model-selection errors need separate attention.

## Try it out

1. Start a task and interrupt it with “Actually, open Calculator.” Check that the newest words appear while the task status remains visible.
2. Mute during a task, then press Stop. Confirm the mic changes state independently and Stop disappears on cancellation.
3. Hide a reply and ask another question. Confirm that only the new reply opens.
4. Review a run in the timeline. Compare provider startup, first output, first valid command and action execution separately.
