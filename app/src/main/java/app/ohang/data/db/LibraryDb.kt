package app.ohang.data.db

import android.content.Context
import androidx.room.Database
import androidx.room.Room
import androidx.room.RoomDatabase

@Database(
    entities = [
        Track::class, Like::class, HistoryEntry::class, Download::class,
        Playlist::class, PlaylistTrack::class, PendingOp::class,
    ],
    version = 1,
)
abstract class LibraryDb : RoomDatabase() {
    abstract fun library(): LibraryDao

    companion object {
        fun open(context: Context): LibraryDb =
            Room.databaseBuilder(context, LibraryDb::class.java, "library.db").build()
    }
}
