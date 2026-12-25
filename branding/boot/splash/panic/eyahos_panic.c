// SPDX-License-Identifier: GPL-2.0-only
/*
 * Shows the kernel's last messages when it panics behind the eyahOS boot picture.
 *
 * While the picture is shown, the console in front is in graphics mode and the kernel does not print on it, not even in a
 * panic. This notifier turns it back to text and prints the last messages there. That is enough once the display driver
 * is loaded, because its console writes straight to the memory that is on the screen. Before that, simpledrm needs a
 * worker to copy its console to the screen, and no worker runs after a panic, so the messages are also painted straight
 * into the bootloader's framebuffer.
 *
 * eyahos-splash loads this before its first picture and removes it when the desktop is there.
 */
#include <linux/tty.h>
#include <linux/console.h>
#include <linux/console_struct.h>
#include <linux/font.h>
#include <linux/io.h>
#include <linux/kd.h>
#include <linux/kmsg_dump.h>
#include <linux/module.h>
#include <linux/of.h>
#include <linux/of_address.h>
#include <linux/panic_notifier.h>
#include <linux/selection.h>
#include <linux/vt_kern.h>

static u8 __iomem *screen;
static u32 width, height, stride;
static const struct font_desc *font;
static char text[4096];

static void paint(const char *s, size_t len)
{
	unsigned int cols = width / font->width, rows = height / font->height;
	unsigned int pitch = font_glyph_pitch(font->width);
	const u8 *glyphs = font_data_buf(font->data);
	unsigned int lines = 1, col = 0, skip, row = 0, x, y;
	size_t i;

	for (i = 0; i < len; i++) {
		if (s[i] == '\n' || col == cols) {
			lines++;
			col = 0;
		}
		if (s[i] != '\n')
			col++;
	}
	skip = lines > rows ? lines - rows : 0;

	memset_io(screen, 0, stride * height);
	for (i = 0, col = 0; i < len; i++) {
		const u8 *g;

		if (s[i] == '\n' || col == cols) {
			row++;
			col = 0;
		}
		if (s[i] == '\n')
			continue;
		if (row >= skip && row - skip < rows && s[i] > ' ' && s[i] <= '~') {
			g = glyphs + s[i] * pitch * font->height;
			for (y = 0; y < font->height; y++) {
				u8 __iomem *p = screen + ((row - skip) * font->height + y) * stride + col * font->width * 4;

				for (x = 0; x < font->width; x++)
					if (g[y * pitch + x / 8] & (0x80 >> (x % 8)))
						writel(0xffe0e0e0, p + x * 4);
			}
		}
		col++;
	}
}

static int on_panic(struct notifier_block *nb, unsigned long event, void *msg)
{
	struct vc_data *vc = vc_cons[fg_console].d;
	struct kmsg_dump_iter iter;
	char *s = text, *line;
	size_t len = 0;

	kmsg_dump_rewind(&iter);
	if (!kmsg_dump_get_buffer(&iter, false, text, sizeof(text) - 1, &len))
		len = 0;
	text[len] = 0;

	if (screen)
		paint(text, len);

	if (vc && vc->vc_mode != KD_TEXT) {
		int i;

		/* The picture's console has all its colours set to the background, see enter_stage() in main.rs. */
		for (i = 0; i < 16; i++) {
			vc->vc_palette[i * 3] = default_red[i];
			vc->vc_palette[i * 3 + 1] = default_grn[i];
			vc->vc_palette[i * 3 + 2] = default_blu[i];
		}
		vc->vc_mode = KD_TEXT;
		do_unblank_screen(1);
		while ((line = strsep(&s, "\n")))
			if (*line)
				pr_emerg("| %s\n", line);
	}
	return NOTIFY_DONE;
}

/* Late, so that what other notifiers report is shown as well. */
static struct notifier_block block = { .notifier_call = on_panic, .priority = INT_MIN + 1 };

static int __init eyahos_panic_init(void)
{
	struct device_node *np = of_find_compatible_node(NULL, NULL, "simple-framebuffer");
	struct resource res;
	const char *format;

	font = find_font("TER16x32");
	if (np && font && !of_property_read_u32(np, "width", &width) && !of_property_read_u32(np, "height", &height) &&
	    !of_property_read_u32(np, "stride", &stride) && !of_property_read_string(np, "format", &format) &&
	    (!strcmp(format, "a8r8g8b8") || !strcmp(format, "x8r8g8b8")) &&
	    !of_address_to_resource(np, 0, &res) && stride >= width * 4 &&
	    resource_size(&res) >= (resource_size_t)stride * height)
		screen = ioremap_wc(res.start, (size_t)stride * height);
	of_node_put(np);
	if (!screen)
		pr_info("eyahos_panic: no bootloader framebuffer, using the console only\n");
	return atomic_notifier_chain_register(&panic_notifier_list, &block);
}

static void __exit eyahos_panic_exit(void)
{
	atomic_notifier_chain_unregister(&panic_notifier_list, &block);
	if (screen)
		iounmap(screen);
}

module_init(eyahos_panic_init);
module_exit(eyahos_panic_exit);
MODULE_DESCRIPTION("Shows the last kernel messages in a panic behind the eyahOS boot picture");
MODULE_LICENSE("GPL");
