package com.emufleet.reader;

import android.content.ContentResolver;
import android.database.Cursor;
import android.net.Uri;
import android.provider.CalendarContract.Events;
import android.provider.CallLog.Calls;
import android.provider.ContactsContract.CommonDataKinds.Email;
import android.provider.ContactsContract.CommonDataKinds.Phone;
import android.provider.ContactsContract.Contacts;
import android.provider.Telephony.Sms;

import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

/** What a person keeps on a phone: contacts, messages, calls and events. */
final class People {
    private interface Entry {
        JSONObject of(Cursor row) throws JSONException;
    }

    private static JSONArray rows(ContentResolver from, Uri uri, String where, String[] with, Entry entry)
            throws JSONException {
        JSONArray all = new JSONArray();
        try (Cursor rows = from.query(uri, null, where, with, null)) {
            while (rows.moveToNext()) {
                all.put(entry.of(rows));
            }
        }
        return all;
    }

    private static String text(Cursor row, String column) {
        return row.getString(row.getColumnIndexOrThrow(column));
    }

    private static long number(Cursor row, String column) {
        return row.getLong(row.getColumnIndexOrThrow(column));
    }

    private static JSONArray of(ContentResolver from, Uri uri, String column, String contact) throws JSONException {
        JSONArray all = new JSONArray();
        JSONArray rows = rows(from, uri, "contact_id = ?", new String[] {contact},
                row -> new JSONObject().put("one", text(row, column)));
        for (int i = 0; i < rows.length(); i++) {
            all.put(rows.getJSONObject(i).get("one"));
        }
        return all;
    }

    static JSONArray contacts(ContentResolver from) throws JSONException {
        return rows(from, Contacts.CONTENT_URI, null, null, row -> new JSONObject()
                .put("name", text(row, Contacts.DISPLAY_NAME))
                .put("numbers", of(from, Phone.CONTENT_URI, Phone.NUMBER, text(row, Contacts._ID)))
                .put("emails", of(from, Email.CONTENT_URI, Email.ADDRESS, text(row, Contacts._ID))));
    }

    static JSONArray messages(ContentResolver from) throws JSONException {
        return rows(from, Sms.CONTENT_URI, null, null, row -> new JSONObject()
                .put("number", text(row, Sms.ADDRESS)).put("text", text(row, Sms.BODY)).put("at", number(row, Sms.DATE))
                .put("is_read", number(row, Sms.READ) == 1)
                .put("is_sent", number(row, Sms.TYPE) == Sms.MESSAGE_TYPE_SENT));
    }

    static JSONArray calls(ContentResolver from) throws JSONException {
        String[] kinds = {"", "incoming", "outgoing", "missed"};
        return rows(from, Calls.CONTENT_URI, null, null, row -> new JSONObject()
                .put("number", text(row, Calls.NUMBER)).put("at", number(row, Calls.DATE))
                .put("seconds", number(row, Calls.DURATION)).put("kind", kinds[(int) number(row, Calls.TYPE)]));
    }

    static JSONArray calendar(ContentResolver from) throws JSONException {
        return rows(from, Events.CONTENT_URI, null, null, row -> new JSONObject()
                .put("title", text(row, Events.TITLE)).put("starts_at", number(row, Events.DTSTART))
                .put("ends_at", number(row, Events.DTEND)).put("place", text(row, Events.EVENT_LOCATION)));
    }

    private People() {}
}
