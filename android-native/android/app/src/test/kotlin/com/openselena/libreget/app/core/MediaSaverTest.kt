package com.openselena.libreget.app.core

import org.junit.Assert.assertEquals
import org.junit.Test

class MediaSaverTest {

  @Test
  fun placeFor_routesFilesToDownloadsBucket() {
    assertEquals(MediaSaver.Place.Music, MediaSaver.placeFor("audio"))
    assertEquals(MediaSaver.Place.Pictures, MediaSaver.placeFor("image"))
    assertEquals(MediaSaver.Place.Movies, MediaSaver.placeFor("video"))
    assertEquals(MediaSaver.Place.Downloads, MediaSaver.placeFor("file"))
    assertEquals(MediaSaver.Place.Downloads, MediaSaver.placeFor(""))
  }

  @Test
  fun fallbackMimeForKind_usesOctetStreamForNonMedia() {
    assertEquals("audio/*", MediaSaver.fallbackMimeForKind("audio"))
    assertEquals("image/*", MediaSaver.fallbackMimeForKind("image"))
    assertEquals("video/*", MediaSaver.fallbackMimeForKind("video"))
    assertEquals("application/octet-stream", MediaSaver.fallbackMimeForKind("file"))
    assertEquals("application/octet-stream", MediaSaver.fallbackMimeForKind(""))
  }

  @Test
  fun treeFolderLabel_stripsStorageVolumePrefix() {
    assertEquals("Download/Videos", MediaSaver.treeFolderLabel("primary:Download/Videos"))
    assertEquals("Custom folder", MediaSaver.treeFolderLabel("primary:"))
    assertEquals("Custom folder", MediaSaver.treeFolderLabel(""))
  }
}
