"""Make libssc sleep while it waits, instead of polling and using a whole CPU core.

ssc_common_wait_sync_context() calls g_main_context_iteration(ctx, FALSE) in a loop.
This changes FALSE to TRUE in the packaged arm64 library (libssc2 0.4.4-2.1).
Usage: fix-libssc-wait.py INPUT OUTPUT
"""
import hashlib, sys

SHA = "c45bc140ff26598c7ce315cad81cec8fe711dc02d70dc7788abc009a9ec88ac9"
data = open(sys.argv[1], "rb").read()
if hashlib.sha256(data).hexdigest() != SHA:
    sys.exit("unexpected libssc build, not patching")
old = bytes.fromhex("01008052" "64f5ff97")  # mov w1, #0; bl g_main_context_iteration
new = bytes.fromhex("21008052" "64f5ff97")  # mov w1, #1; bl g_main_context_iteration
if data.count(old) != 1:
    sys.exit("call not found exactly once")
open(sys.argv[2], "wb").write(data.replace(old, new))
