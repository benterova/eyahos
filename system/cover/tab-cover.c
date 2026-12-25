/* Runs a command when the magnetic cover closes or opens.
 * The magnet sensor sits behind Qualcomm's sensor processor, so there is no kernel input device for it.
 * usage: tab-cover COMMAND    COMMAND gets "closed" or "open" as its argument. */
#include <gio/gio.h>
#include <stdio.h>
#include <stdlib.h>

/* From libssc (libssc2), whose package has no header files. */
extern void ssc_sensor_new (gchar *data_type, GCancellable *c, GAsyncReadyCallback cb, gpointer data);
extern GObject *ssc_sensor_new_finish (GAsyncResult *result, GError **error);
extern void ssc_sensor_open (GObject *sensor, GCancellable *c, GAsyncReadyCallback cb, gpointer data);
extern gboolean ssc_sensor_open_finish (GObject *sensor, GAsyncResult *result, GError **error);

#define HALL_EVENT 770   /* sns_hall.proto: field 1 is 0 = far, 1 = near */
#define SETTLE_MS  300   /* ignore a magnet that only passes by */
#define START_S    40

static const char *command;
static guint64 uid_high, uid_low;
static int seen = -1, acted = -1;
static int was_closed;   /* closed and opened again while the tablet slept: both arrive at once on waking */
static guint settle, start_limit;
static GObject *sensor;

static void fail (const char *what, GError *e)
{
	g_printerr ("%s: %s\n", what, e ? e->message : "no such sensor");
	exit (1);   /* systemd starts it again */
}

static gboolean act (gpointer unused)
{
	settle = 0;
	if (seen == acted && !(was_closed && !seen)) {
		was_closed = 0;
		return G_SOURCE_REMOVE;
	}
	was_closed = 0;
	/* The first value only tells how things are. */
	if (acted != -1) {
		const char *argv[] = { command, seen ? "closed" : "open", NULL };
		GError *e = NULL;
		g_print ("%s\n", argv[1]);
		if (!g_spawn_async (NULL, (char **) argv, NULL, 0, NULL, NULL, NULL, &e)) {
			g_printerr ("%s\n", e->message);
			g_clear_error (&e);
		}
	} else
		g_print ("cover is %s\n", seen ? "closed" : "open");
	acted = seen;
	return G_SOURCE_REMOVE;
}

/* Value of protobuf field 1 (a varint), or -1. */
static int near_value (const guint8 *d, gsize n)
{
	for (gsize i = 0; i + 1 < n; i += 2) {
		if (d[i] & 0x87 || d[i + 1] & 0x80)
			return -1;   /* not one of the two small fields of this message */
		if (d[i] == 0x08)
			return d[i + 1] <= 1 ? d[i + 1] : -1;
	}
	return -1;
}

static void set (int near)
{
	seen = near;
	if (near)
		was_closed = 1;
	if (settle)
		g_source_remove (settle);
	settle = g_timeout_add (SETTLE_MS, act, NULL);
}

static gboolean set_idle (gpointer near) { set (GPOINTER_TO_INT (near)); return G_SOURCE_REMOVE; }

/* May run on another thread. */
static void report (GObject *client, guint id, guint64 high, guint64 low, GArray *buf, gpointer unused)
{
	int near;
	if (id != HALL_EVENT || high != uid_high || low != uid_low)
		return;
	near = near_value ((const guint8 *) buf->data, buf->len);
	if (near < 0)
		g_printerr ("message not understood, %u bytes\n", buf->len);
	else
		g_idle_add (set_idle, GINT_TO_POINTER (near));
	if (start_limit) { g_source_remove (start_limit); start_limit = 0; }
}

static void opened (GObject *o, GAsyncResult *r, gpointer unused)
{
	GError *e = NULL;
	if (!ssc_sensor_open_finish (sensor, r, &e))
		fail ("open", e);
	if (start_limit) { g_source_remove (start_limit); start_limit = 0; }
	g_print ("listening\n");
}

static void found (GObject *o, GAsyncResult *r, gpointer unused)
{
	GError *e = NULL;
	GObject *client = NULL;
	sensor = ssc_sensor_new_finish (r, &e);
	if (!sensor)
		fail ("hall sensor", e);
	g_object_get (sensor, "uid-high", &uid_high, "uid-low", &uid_low, "client", &client, NULL);
	/* Opening it fails if it is there but not available. The "available" property of libssc 0.4.4 cannot be read. */
	if (!client || !(uid_high | uid_low))
		fail ("hall sensor", NULL);
	g_signal_connect (client, "report", G_CALLBACK (report), NULL);
	ssc_sensor_open (sensor, NULL, opened, NULL);
}

static gboolean too_slow (gpointer unused) { g_printerr ("no answer from the sensor processor\n"); exit (1); }

int main (int argc, char **argv)
{
	if (argc != 2)
		return 2;
	command = argv[1];
	setvbuf (stdout, NULL, _IOLBF, 0);
	start_limit = g_timeout_add_seconds (START_S, too_slow, NULL);
	ssc_sensor_new ("hall", NULL, found, NULL);
	g_main_loop_run (g_main_loop_new (NULL, FALSE));
}
