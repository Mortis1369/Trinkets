Project name — Trinkets

Language — Rust. #of course it is, what else do I use?

Goal:
Universal programmer. Able to detect whatever programmer is plugged in, and match the workflow to read and write with that programmer.
XGPRO T48 is something that is only available through their own software, and that bothers me. minipro apparently has worked out a lot of the logic, but it isn't perfect.

Stage 1 — Ghidra. See if you can pull anything out of the installer, or what is installed on my computer. Dump to folder "T48 Dump".
Ghidra is not installed, but the files have been downloaded. They are at "D:\ghidra-master". Please install them to begin with.

Stage 2 — collect protocols. I have also downloaded neoprogrammer, minipro, and asprogrammer. Neoprogrammer is not source code, despite it being GPL I was unable to find it. There should still be useful information in it though. The other two are source. All three should be listed in credits.

Stage 3 — Build.
—UI should be Dark only. Blacks and greys, but an accent of violet (hex: #791eef)
—Style should be similar to VSCODE: New, Load, erase, blank check, verify, write, etc. on the left panel, with the code that is loaded on the right. 
—Multi-load and compare function. Be able to load two binaries side by side and compare the two, highlighting the differences between them.
—Tool should be self contained with everything it needs to function built in. No dependencies assumed per system. Drivers included.
—Ultimately, tool will be written for Windows, macOS, and Linux. I find it is better to state this from the beginning.

*addendum*
Keep a log of what you do. Decisions that you need me for, keep them concise. When finishing the session, assume that there is a possibility of me not continuing right then, and write a handoff.md.
Also, you will be facing adversarial review from other models, and you will be reviewing their work. The log, therefore, should be agnostic. Call it "agents.md"
Each entry is started with a time check, and signed with your name. I will provide updates through updates.md, so if that file exists check that first, then check agents.md, before continuing your work.
If you were the last model to work on it, pick up where you left off. If the model to work on it last was someone other than you, begin with an evaluation of their work: what did they do right, what would you have done differently, what could/should be improved. Ask me before making the improvements you think should be made, or errors that should be fixed.