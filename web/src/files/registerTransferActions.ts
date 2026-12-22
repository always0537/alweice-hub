// What pasting from another machine (PRD-39 S7) puts at the bottom of the files panel; App
// imports it once.
import NoTrashAsk from '../components/files/NoTrashAsk.vue'
import TransferPlanning from '../components/files/TransferPlanning.vue'
import { addPanelFooter } from './footer'

addPanelFooter('transfer-planning', 25, TransferPlanning, 'area')
// With the panel's bottom, which shows also while Recently deleted hides the tree.
addPanelFooter('transfer-no-trash', 96, NoTrashAsk, 'area')
