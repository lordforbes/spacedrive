# Spacedrive DA Preview 0.2.2

Fixes a freeze: after some hours the list of drives could stop answering, and
adding a folder then waited for ever until the app was restarted. A path lookup
and the periodic disk refresh each held a lock that the other one needed.

Also fixes a crash when a cloud connection that was not in the lookup cache was
looked up.

Everything else is 0.2.1. Only `sd-daemon` is rebuilt; the native app is the
0.2.1 binary, because its sources did not change.
